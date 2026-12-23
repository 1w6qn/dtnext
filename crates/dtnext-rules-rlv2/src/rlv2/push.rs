use dtnext_rules_core::prelude::*;
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub struct PushSnapshot {
    theme:String,
    observed:Value,
    sky:Option<bool>,
}

const RELIC_ASSIGNED: &str = "rlv2RelicAssignCharBuff";

impl PushSnapshot {
    pub fn capture(state: &mut PlayerState) -> Option<Self> {
        // A notification observes specific facts. It must not clone the full map,
        // inventory or native operator loadouts for every shop, dice and move.
        let theme=state.get_str(&["rlv2","current","game","theme"])?;
        let chars:Map<String,Value>=state.object_rows(&["rlv2","current","troop","chars"]).into_iter().flatten().map(|(id,row)|{
            let mut relevant=Map::with_capacity(3);
            for key in ["type","charId","charBuff"]{if let Some(v)=row.get_value(key){relevant.insert(key.into(),v);}}
            (id.to_string(),Value::Object(relevant))
        }).collect();
        let mut observed=json!({"troop":{"chars":chars}});
        for key in ["expedition","expeditionDetails"]{if let Some(v)=state.get(&["rlv2","current","troop",key]){observed["troop"][key]=v;}}
        if let Some(v)=state.get(&["rlv2","current","buff","squadBuff"]){observed["buff"]["squadBuff"]=v;}
        if let Some(v)=state.get(&["rlv2","current","player","pending"]){
            observed["player"]["pending"]=Value::Array(v.array_items().filter(|event|["battleShop","shop","drawCopper"].iter().any(|field|event["content"].get(*field).is_some())).cloned().collect());
        }
        if theme=="rogue_4" {
            for field in ["limitWeight","fragments"]{if let Some(v)=state.get(&["rlv2","current","module","fragment",field]){observed["module"]["fragment"][field]=v;}}
            if let Some(v)=state.get(&["rlv2","current","player","traderReturn","FRAGMENT"]){observed["player"]["traderReturn"]["FRAGMENT"]=v;}
        }
        let sky=if theme=="rogue_5" {
            if let Some(v)=state.get(&["rlv2","current","module","wrath","wraths"]){observed["module"]["wrath"]["wraths"]=v;}
            state.get_i64(&["rlv2","current","player","cursor","zone"]).map(|zone|state.object_row(&["rlv2","current","module","sky","zones",&zone.to_string()]).is_some())
        }else{None};
        Some(Self{theme,observed,sky})
    }

    pub fn after<E>(
        self,
        state: &mut PlayerState,
        package: &Package,
        existing_pushes: impl FnOnce() -> Result<Vec<Value>, E>,
    ) -> Result<Vec<Value>, E> {
        let Some(next)=Self::capture(state) else{return Ok(Vec::new())};
        if self.theme!=next.theme{return Ok(Vec::new())}
        let left_sky=self.sky==Some(true)&&next.sky==Some(false);
        let topic=self.theme.as_str();
        let before=self.observed;
        let after=next.observed;
        let mut push = Vec::new();
        if topic == "rogue_4" {
            let a = &before["module"]["fragment"];
            let b = &after["module"]["fragment"];
            if let (Some(old), Some(new)) = (a["limitWeight"].as_i64(), b["limitWeight"].as_i64()) {
                if new > old {
                    push.push(message("rlv2LevelUpMaxWeight", json!({"count":new-old})));
                }
            }
            // 驮兽专属弹窗已经展示这些实例，同批其它思绪仍走通用提示。
            let trader = after["player"]["traderReturn"]["FRAGMENT"].array_items()
                .filter_map(|item| item["instId"].as_str())
                .collect::<BTreeSet<_>>();
            let fragments: Vec<_> = entries(&b["fragments"])
                .into_iter()
                .filter_map(|(slot, item)| {
                    if trader.contains(slot)
                        || a["fragments"].get(slot).is_some()
                        || item["used"].as_bool() == Some(true)
                    {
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
            let old = a.get(id);
            if old.is_none() && new["type"].as_str() == Some("MERCENARY") {
                if let Some(char_id) = new["charId"].as_str() {
                    joined.push(char_id);
                }
            }
            let old_buffs = old.map(|ch| strings(&ch["charBuff"])).unwrap_or_default();
            let new_buffs = strings(&new["charBuff"]);
            for buff in new_buffs.difference(&old_buffs) {
                gained.entry(*buff).or_default().push(id);
            }
            if old_buffs.difference(&new_buffs).next().is_some() {
                lost.push(id);
            }
        }
        if !lost.is_empty() {
            push.push(message("rlv2LoseCharBuff", json!({"charList":lost})));
        }
        // 同一请求可能给多人施加不同增益，专属提示只替代已通知的实例和标记。
        let squad_before = strings(&before["buff"]["squadBuff"]);
        let squad_after = strings(&after["buff"]["squadBuff"]);
        let newly_added = squad_after.difference(&squad_before).copied().collect::<BTreeSet<_>>();
        let recorded = if !newly_added.is_empty() || topic == "rogue_6" && !gained.is_empty() {
            existing_pushes()?
        } else { Vec::new() };
        if topic == "rogue_6" && !gained.is_empty() {
            for event in &recorded {
                if event["path"] != RELIC_ASSIGNED {
                    continue;
                }
                let payload = &event["payload"];
                let Some(relic) = payload["relicId"].as_str() else { continue };
                let assigned = strings(&payload["instIds"]);
                for marker in rogue_6_relics::assignment_markers(package, relic) {
                    if let Some(chars) = gained.get_mut(marker.as_str()) {
                        chars.retain(|id| !assigned.contains(*id));
                    }
                }
            }
        }
        for (buff_id, chars) in gained {
            if chars.is_empty() {
                continue;
            }
            push.push(message(
                "rlv2GotCharBuff",
                json!({"charList":chars,"buffId":buff_id}),
            ));
        }
        let announced: BTreeSet<&str> = recorded.iter().filter(|event| event["path"] == "rlv2GotSquadBuff")
            .flat_map(|event| event["payload"]["idList"].array_items().filter_map(Value::as_str)).collect();
        let new: Vec<_> = newly_added.difference(&announced).copied().collect();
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
            push.push(empty("rlv2ShopRefresh"));
        }
        if topic == "rogue_5" {
            if left_sky {
                push.push(empty("rlv2LeaveSkyZone"));
            }
            rogue_5_copper::transition_pushes(package, &before, &after, &mut push);
        }
        Ok(push)
    }
}

/// 挑战 grade 1 表示可进入，2 表示已完成；已解锁后首次完成不是解锁。
pub fn newly_unlocked_challenge(topic: &str, before: &Value, after: &Value) -> Option<Value> {
    let before = &before["challenge"]["grade"];
    let added: Vec<_> = entries(&after["challenge"]["grade"])
        .into_iter()
        .filter(|(id, status)| status.as_i64() == Some(1) && before[*id].i64_or_zero() == 0)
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
    let mut fields = Map::with_capacity(2);
    fields.insert("path".into(), Value::String(path.to_owned()));
    fields.insert("payload".into(), payload);
    Value::Object(fields)
}

pub(super) fn empty(path: &str) -> Value {
    message(path, json!({}))
}

pub(super) fn node_arrive(kind: i64) -> Value {
    message("rlv2NodeArrive", json!({"nodeType":kind}))
}

fn string_list(ids: impl IntoIterator<Item = impl Into<String>>) -> Value {
    Value::Array(ids.into_iter().map(|id| Value::String(id.into())).collect())
}

// 开局按节点 ID 倒序，移动按集合顺序。这里不排序、不去重，也不丢弃空列表。
pub(super) fn node_change(ids: impl IntoIterator<Item = impl Into<String>>) -> Value {
    let mut payload = json!({});
    payload["nodeList"] = string_list(ids);
    message("rlv2NodeChange", payload)
}

pub(super) fn buoy_appeared(id: &str) -> Value {
    message("rlv2GotNodeBuoy", json!({"id":id}))
}

pub(super) fn random_relic(id: &str) -> Value {
    message("rlv2GotRandRelic", json!({"idList":[id]}))
}

pub(super) fn relic_assigned(
    id: &str,
    instances: impl IntoIterator<Item = impl Into<String>>,
) -> Value {
    let mut payload = json!({"relicId":id});
    payload["instIds"] = string_list(instances);
    message(RELIC_ASSIGNED, payload)
}

pub(super) fn change_ending() -> Value {
    empty("rlv2ChangeEnding")
}

pub(super) const SCRAP_LIMIT: &str = "rlv2ScrapLimit";

pub(super) fn scrap_limit() -> Value {
    empty(SCRAP_LIMIT)
}

fn strings(v: &Value) -> BTreeSet<&str> {
    v.array_items()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
        .collect()
}

fn entries(v: &Value) -> Vec<(&str, &Value)> {
    let mut rows: Vec<_> = v.object_entries()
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
