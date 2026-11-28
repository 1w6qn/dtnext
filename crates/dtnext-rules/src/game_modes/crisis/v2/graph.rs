use super::*;

pub(super) fn selection(
    detail: &Value,
    record: &Value,
    slots: &[String],
) -> Result<Vec<String>, RuleError> {
    let nodes = detail["nodeDataMap"]
        .as_object()
        .ok_or_else(|| RuleError::internal("危机合约 V2 指标目录缺失"))?;
    let mut requested = BTreeSet::new();
    let mut selected = BTreeSet::new();
    let mut groups = BTreeSet::new();
    for slot in slots {
        if !requested.insert(slot.as_str()) {
            return Err(RuleError::bad_request("危机合约 V2 指标重复"));
        }
        let node = nodes
            .get(slot)
            .ok_or_else(|| RuleError::bad_request("危机合约 V2 指标不属于本地图"))?;
        if json_str(node, "nodeType") != "NORMAL" {
            return Err(RuleError::bad_request("危机合约 V2 节点不可选"));
        }
        let rune_id = json_str(node, "runeId");
        if rune_id.is_empty() || detail["runeDataMap"].get(rune_id).is_none() {
            return Err(RuleError::bad_request("危机合约 V2 指标定义缺失"));
        }
        let group = json_str(node, "mutualExclusionGroup");
        if !group.is_empty() && !groups.insert(group) {
            return Err(RuleError::bad_request("危机合约 V2 指标互斥"));
        }
        if detail["dailyRuneUnlcokDataMap"].get(slot).is_some()
            && json_i64(&record["exRunes"], slot) < RUNE_UNLOCKED
        {
            return Err(RuleError::bad_request("危机合约 V2 额外指标尚未解锁"));
        }
        selected.insert(slot.as_str());
    }

    let mut queue: Vec<&str> = nodes
        .iter()
        .filter_map(|(id, node)| match json_str(node, "nodeType") {
            "START" => Some(id.as_str()),
            "KEYPOINT" if node_ready(record, id) => Some(id.as_str()),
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
    if !selected.is_subset(&reached) {
        return Err(RuleError::bad_request("危机合约 V2 指标未连接到可用起点"));
    }
    Ok(slots
        .iter()
        .filter(|slot| selected.contains(slot.as_str()))
        .cloned()
        .collect())
}

fn node_ready(record: &Value, id: &str) -> bool {
    json_i64(&record["challenge"], id) >= CRISIS_V2_STATE_READY
}

fn strings(list: &Value) -> impl Iterator<Item = &str> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

#[derive(Default)]
pub(super) struct Score {
    pub current: [i64; 6],
    pub rune_ids: Vec<String>,
    pub packs: BTreeSet<String>,
}

fn add_score(out: &mut Score, node: &Value, field: &str) {
    if let Some(dimension) = node["dimension"].as_u64().filter(|n| *n < 6) {
        out.current[dimension as usize] += json_i64(node, field);
    }
}

pub(super) fn score(detail: &Value, selected: &[String]) -> Score {
    let mut out = Score::default();
    let slots: BTreeSet<&str> = selected.iter().map(String::as_str).collect();
    let nodes = &detail["nodeDataMap"];
    let runes = &detail["runeDataMap"];
    for slot in selected {
        let id = json_str(&nodes[slot], "runeId");
        if !id.is_empty() {
            add_score(&mut out, &runes[id], "score");
            out.rune_ids.push(id.to_owned());
        }
    }

    let mut packs: BTreeMap<&str, BTreeMap<&str, (i64, bool)>> = BTreeMap::new();
    for (slot, node) in nodes.as_object().into_iter().flatten() {
        let pack = json_str(node, "slotPackId");
        if pack.is_empty() || json_str(node, "nodeType") != "NORMAL" {
            continue;
        }
        // 轮换追加指标归属扩展集，不参与原指标集的达成判定。
        if detail["dailyRuneUnlcokDataMap"].get(slot).is_some() {
            continue;
        }
        let group = match json_str(node, "mutualExclusionGroup") {
            "" => slot,
            id => id,
        };
        let score = json_i64(&runes[json_str(node, "runeId")], "score");
        let choice = (score, slots.contains(slot.as_str()));
        let highest = packs
            .entry(pack)
            .or_default()
            .entry(group)
            .or_insert(choice);
        *highest = (*highest).max(choice);
    }
    for (id, groups) in packs {
        let bag = &detail["bagDataMap"][id];
        if !bag.is_null() && groups.values().all(|(_, selected)| *selected) {
            add_score(&mut out, bag, "rewardScore");
            out.packs.insert(id.to_owned());
        }
    }
    out
}

pub(super) fn challenges<'a>(
    detail: &'a Value,
    score: &'a [i64; 6],
    selected: &'a [String],
) -> impl Iterator<Item = &'a str> {
    detail["challengeNodeDataMap"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(move |(id, node)| {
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
            (count >= need).then_some(id.as_str())
        })
}
