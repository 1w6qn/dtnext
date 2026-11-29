//! 仅投影同一局已提交的变化。已有阶段规则生成的推送保留原顺序。
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub struct PushSnapshot(Value);

impl PushSnapshot {
    pub fn capture(state: &mut PlayerState) -> Option<Self> {
        state
            .get(&["rlv2", "current"])
            .filter(|v| v.pointer("/game/theme").and_then(Value::as_str).is_some())
            .map(Self)
    }

    pub fn after(self, state: &mut PlayerState, package: &Package) -> Vec<Value> {
        let Some(Self(after)) = Self::capture(state) else {
            return Vec::new();
        };
        let before = self.0;
        let topic = before["game"]["theme"].as_str().unwrap_or_default();
        if before["game"]["theme"] != after["game"]["theme"] {
            return Vec::new();
        }
        let mut push = Vec::new();
        if topic == "rogue_4" {
            let a = &before["module"]["fragment"];
            let b = &after["module"]["fragment"];
            if let (Some(old), Some(new)) = (a["limitWeight"].as_i64(), b["limitWeight"].as_i64()) {
                if new > old {
                    push.push(message("rlv2LevelUpMaxWeight", json!({"count":new-old})));
                }
            }
            let fragments: Vec<_> = entries(&b["fragments"])
                .into_iter()
                .filter_map(|(slot, item)| {
                    if a["fragments"].get(slot).is_some() || item["used"].as_bool() == Some(true) {
                        return None;
                    }
                    Some(json!({
                        "id":item["id"].as_str()?, "instId":slot,
                        "weight":item["weight"].as_i64()?, "value":item["value"].as_i64()?,
                    }))
                })
                .collect();
            if !fragments.is_empty() {
                push.push(message(
                    "rlv2GotRandFragment",
                    json!({"fragmentList":fragments}),
                ));
            }
        }
        let a = &before["troop"]["chars"];
        let b = &after["troop"]["chars"];
        let mut gained = BTreeMap::<&str, Vec<&str>>::new();
        let mut lost = Vec::new();
        let mut joined = Vec::new();
        for (id, new) in entries(b) {
            if let Some(old) = a.get(id) {
                let old_buffs = strings(&old["charBuff"]);
                let new_buffs = strings(&new["charBuff"]);
                for buff in new_buffs.difference(&old_buffs) {
                    gained.entry(*buff).or_default().push(id);
                }
                if old_buffs.difference(&new_buffs).next().is_some() {
                    lost.push(id);
                }
            } else if new["type"].as_str() == Some("MERCENARY") {
                if let Some(char_id) = new["charId"].as_str() {
                    joined.push(char_id);
                }
            }
        }
        if !lost.is_empty() {
            push.push(message("rlv2LoseCharBuff", json!({"charList":lost})));
        }
        for (buff_id, chars) in gained {
            push.push(message(
                "rlv2GotCharBuff",
                json!({"charList":chars,"buffId":buff_id}),
            ));
        }
        let a = strings(&before["buff"]["squadBuff"]);
        let b = strings(&after["buff"]["squadBuff"]);
        let new: Vec<_> = b.difference(&a).copied().collect();
        if !new.is_empty() {
            push.push(message("rlv2GotSquadBuff", json!({"idList":new})));
        }
        if !joined.is_empty() {
            push.push(message("rlv2MercenaryJoin", json!({"charIdList":joined})));
        }

        let old = strings(&before["troop"]["expedition"]);
        let new = strings(&after["troop"]["expedition"]);
        let mut travel = BTreeMap::<i64, Vec<&str>>::new();
        for id in new.difference(&old) {
            if let Some(kind @ 1..=6) = after["troop"]["expeditionDetails"][*id].as_i64() {
                travel.entry(kind).or_default().push(id);
            }
        }
        for (kind, ids) in travel {
            push.push(message("rlv2Travel", json!({"charList":ids,"type":kind})));
        }
        if refreshed(&before, &after) {
            push.push(message("rlv2ShopRefresh", json!({})));
        }
        if topic == "rogue_5" {
            let sky = |v: &Value| {
                v.pointer("/player/cursor/zone")
                    .and_then(Value::as_i64)
                    .is_some_and(|zone| portal::is_sky_zone(v, zone))
            };
            if sky(&before)
                && !sky(&after)
                && after
                    .pointer("/player/cursor/zone")
                    .and_then(Value::as_i64)
                    .is_some()
            {
                push.push(message("rlv2LeaveSkyZone", json!({})));
            }
            jiyuan_copper::transition_pushes(package, &before, &after, &mut push);
        }
        push
    }
}

/// 挑战 grade 1 表示可进入，2 表示已完成；已解锁后首次完成不是解锁。
pub fn newly_unlocked_challenge(topic: &str, before: &Value, after: &Value) -> Option<Value> {
    let before = &before["challenge"]["grade"];
    let added: Vec<_> = entries(&after["challenge"]["grade"])
        .into_iter()
        .filter(|(id, status)| status.as_i64() == Some(1) && before[*id].as_i64().unwrap_or(0) == 0)
        .map(|(id, _)| id)
        .collect();
    (!added.is_empty()).then(|| {
        message(
            "rlv2UnlockChallenge",
            json!({
                "topicId": topic, "unlockChallengesList": added,
            }),
        )
    })
}

pub(super) fn message(path: &str, payload: Value) -> Value {
    json!({"path":path,"payload":payload})
}

fn strings(v: &Value) -> BTreeSet<&str> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
        .collect()
}

fn entries(v: &Value) -> Vec<(&str, &Value)> {
    let mut rows: Vec<_> = v
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| (key.as_str(), value))
        .collect();
    rows.sort_unstable_by_key(|(key, _)| *key);
    rows
}

fn shop(v: &Value) -> Option<(&str, &Value)> {
    v.pointer("/player/pending")?
        .as_array()?
        .iter()
        .find_map(|event| {
            Some((
                event["index"].as_str()?,
                event
                    .pointer("/content/battleShop")
                    .or_else(|| event.pointer("/content/shop"))?,
            ))
        })
}

fn refreshed(before: &Value, after: &Value) -> bool {
    let (Some((old_index, old)), Some((new_index, new))) = (shop(before), shop(after)) else {
        return false;
    };
    old_index == new_index
        && old["goods"] != new["goods"]
        && old["refreshCnt"]
            .as_i64()
            .zip(new["refreshCnt"].as_i64())
            .is_some_and(|(a, b)| b < a)
}
