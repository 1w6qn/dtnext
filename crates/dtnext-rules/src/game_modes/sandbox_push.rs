use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::prelude::*;

use super::sandbox::number;

fn flag(v: &Value) -> bool {
    v.as_bool().unwrap_or_else(|| number(v) > 0)
}
fn ids(v: &Value) -> BTreeSet<&str> {
    v.array_items().filter_map(Value::as_str).collect()
}
fn newly<'a>(a: &Value, b: &'a Value) -> BTreeSet<&'a str> {
    let before = ids(a);
    let mut additions = ids(b);
    additions.retain(|id| !before.contains(*id));
    additions
}
fn changed<'a>(a: &Value, b: &'a Value, eligible: impl Fn(&Value) -> bool) -> Vec<&'a str> {
    let mut keys: Vec<_> = b.object_entries()
        .filter_map(|(id, value)| (eligible(value) && !eligible(&a[id])).then_some(id.as_str()))
        .collect();
    keys.sort_unstable();
    keys
}
pub(super) fn merge(response: &mut Value, events: Vec<Value>) {
    if events.is_empty() {
        return;
    }
    if !response["pushMessage"].is_array() {
        response["pushMessage"] = json!([]);
    }
    let current = response["pushMessage"]
        .as_array_mut()
        .expect("pushMessage array");
    for event in events {
        if !current.contains(&event) {
            current.push(event);
        }
    }
}

struct Notices<'a> {
    version: u8,
    topic: &'a str,
    messages: Vec<Value>,
}

impl<'a> Notices<'a> {
    fn new(version: u8, topic: &'a str, before: &Value, after: &Value) -> Self {
        let mut out = Self { version, topic, messages: Vec::new() };
        let achievements = newly(
            &before["collect"]["complete"]["achievement"],
            &after["collect"]["complete"]["achievement"],
        );
        out.each("Achievement", "achievementId", achievements);
        out
    }

    fn push(&mut self, event: &str, payload: Value) {
        let path = format!("sandboxV{}{event}", self.version);
        self.messages.push(json!({"path": path, "payload": payload}));
    }

    fn each<'b>(&mut self, event: &str, field: &str, ids: impl IntoIterator<Item = &'b str>) {
        for id in ids {
            if !id.is_empty() {
                self.push(event, json!({"topicId": self.topic, (field): id}));
            }
        }
    }

    fn track(&mut self, code: i64, extra: &[&str]) {
        self.push("Track", json!({"topicId": self.topic, "trackType": code, "extraInfos": extra}));
    }

    fn track_collections(&mut self, before: &Value, after: &Value, first: i64) {
        for (key, code) in [("quest", first), ("music", first + 1)] {
            for id in newly(&before["collect"]["complete"][key], &after["collect"]["complete"][key]) {
                self.track(code, &[id]);
            }
        }
    }

    fn quests<'b>(
        &mut self, data: &Value, old: &BTreeMap<&'b str, i64>, new: &BTreeMap<&'b str, i64>,
        prior: &Value, complete: &Value, completed_quests: &'b [String],
    ) {
        self.each("QuestLineStart", "questLineId", started_lines(data, old, new, prior));
        let lines = newly(prior, complete);
        let mut finished: BTreeSet<_> = new.iter().filter_map(|(&id, &state)| {
            (state > 0 && old.get(id).copied().unwrap_or(0) == 0).then_some(id)
        }).collect();
        finished.extend(completed_quests.iter().map(String::as_str));
        // 重启锚点的基地任务线完成后，同步移除并行的子任务。
        if self.version == 3 && lines.contains("basenpcline") {
            finished.extend(old.iter().filter_map(|(&id, &state)| {
                (state == 0 && !new.contains_key(id) && quest_line(data, id) == Some("basenpcline"))
                    .then_some(id)
            }));
        }
        self.each("QuestFinish", "questId", finished);
        self.each("QuestLineFinish", "questLineId", lines);
    }
}

fn progress_done(v: &Value) -> bool {
    let goal = number(&v[1]);
    goal > 0 && number(&v[0]) >= goal
}
fn by_quest(v: &Value) -> BTreeMap<&str, i64> {
    v["quest"]["pending"].array_items()
        .filter_map(|row| Some((row["id"].as_str()?, number(&row["state"]))))
        .collect()
}
fn quest_line<'a>(data: &'a Value, quest: &str) -> Option<&'a str> {
    data["questData"][quest]["questLine"]
        .as_str()
        .filter(|s| !s.is_empty())
}

fn started_lines<'a>(
    data: &'a Value,
    previous: &BTreeMap<&str, i64>,
    current: &BTreeMap<&str, i64>,
    complete: &Value,
) -> BTreeSet<&'a str> {
    let mut existing: BTreeSet<_> = previous
        .keys()
        .filter_map(|id| quest_line(data, id))
        .collect();
    existing.extend(ids(complete));
    current
        .iter()
        .filter_map(|(id, state)| {
            let line = quest_line(data, id)?;
            (*state == 0 && !existing.contains(line)).then_some(line)
        })
        .collect()
}

pub(super) fn v2(
    ctx: &super::sandbox_v2::Context<'_>,
    before: &Value,
    new_game: bool,
    closing_rift: bool,
) -> Vec<Value> {
    let (topic, data, after) = (ctx.topic, ctx.data, &ctx.save);
    let mut out = Notices::new(2, topic, before, after);
    let mut recipes = changed(&before["build"]["book"], &after["build"]["book"], Value::is_number);
    if new_game {
        recipes.retain(|id| data["craftItemData"][*id]["buildingUnlockDesc"] != "初始解锁");
    }
    if !recipes.is_empty() {
        out.push("BuildRecipe", json!({"topicId": topic, "items": recipes}));
        for id in recipes {
            out.track(6, &[id]);
        }
    }
    let foods = changed(&before["cook"]["book"], &after["cook"]["book"], Value::is_number);
    out.each("CookRecipe", "itemId", foods.iter().copied());
    for id in foods {
        out.track(8, &[id]);
    }

    let completed = ctx.mode.initial_completed_lines.unwrap_or(&before["quest"]["complete"]);
    out.quests(data, &by_quest(before), &by_quest(after), completed, &after["quest"]["complete"], &[]);
    let zones = changed(&before["main"]["map"]["zone"], &after["main"]["map"]["zone"], |row| flag(&row["state"]));
    out.each("ZoneUnlock", "zoneId", zones);

    let new_rift = &after["riftInfo"];
    let prev_rift = &before["riftInfo"];
    let res = &new_rift["reservation"];
    let previous_res = &prev_rift["reservation"];
    let game = &new_rift["gameInfo"];
    let previous_game = &prev_rift["gameInfo"];
    let entering =
        game.is_object() && (!previous_game.is_object() || previous_res["instId"] != res["instId"]);
    let main_done = |game: &Value| progress_done(&game["mainProgress"]) && !flag(&game["mainFail"]);
    let pending = number(&previous_game["status"]) == 0
        && !flag(&previous_game["mainFail"]) && !main_done(previous_game);
    let target = [res["mainTarget"].str_or_empty()];
    if entering {
        out.each("RiftMainStart", "targetId", target);
    } else if game.is_object() && previous_game.is_object() {
        if main_done(game) && !main_done(previous_game) {
            out.each("RiftMainFinish", "targetId", target);
        }
        if !main_done(game) && pending && (flag(&game["mainFail"]) || number(&game["status"]) > 0) {
            out.each("RiftMainFail", "targetId", target);
        }
        if progress_done(&game["subProgress"]) && !progress_done(&previous_game["subProgress"]) {
            out.each("RiftSubFinish", "targetId", [res["subTarget"].str_or_empty()]);
        }
    } else if closing_rift && previous_game.is_object() && !game.is_object() && pending {
        out.each("RiftMainFail", "targetId", [previous_res["mainTarget"].str_or_empty()]);
    }

    let challenge = |save: &Value| {
        let conditions = &save["challenge"]["unlock"];
        flag(&save["challenge"]["hasSettleDayDoc"])
            && progress_done(&conditions["challenge_unlock_1"])
            && progress_done(&conditions["challenge_unlock_2"])
    };
    if flag(&data["basicConst"]["isChallengeOpen"]) && challenge(after) && !challenge(before) {
        out.push("UnlockChallengeMode", json!({"topicId": topic}));
    }

    if new_rift["difficultyLvMax"].object_entries()
        .any(|(id, v)| number(v) > number(&prev_rift["difficultyLvMax"][id]))
    {
        out.track(1, &[]);
    }
    for (key, code) in [("shop", 2), ("supply", 4)] {
        if flag(&after[key]["unlock"]) && !flag(&before[key]["unlock"]) {
            out.track(code, &[]);
        }
    }
    if ctx.mode.shop_refreshed && after["shop"]["slots"].array_items().any(|row| row["price"].is_number()) {
        out.track(3, &[]);
    }
    if flag(&before["supply"]["unlock"])
        && number(&after["supply"]["slotCnt"]) > number(&before["supply"]["slotCnt"])
    {
        out.track(5, &[]);
    }
    for id in newly(&before["bank"]["book"], &after["bank"]["book"]) {
        out.track(7, &[id]);
    }
    if number(&after["base"]["baseLv"]) > number(&before["base"]["baseLv"]) {
        out.track(9, &[]);
    }
    out.track_collections(before, after, 10);
    out.messages
}

pub(super) fn v3_achievements(topic: &str, before: &Value, after: &Value) -> Vec<Value> {
    Notices::new(3, topic, before, after).messages
}

pub(super) fn v3(
    topic: &str,
    data: &Value,
    before: &Value,
    after: &Value,
    completed_quests: &[String],
) -> Vec<Value> {
    let mut out = Notices::new(3, topic, before, after);
    let goods = changed(&before["base"]["shop"]["good"], &after["base"]["shop"]["good"], Value::is_object);
    out.each("HomeShopGoodUnlock", "goodId", goods);
    let bands = changed(&before["band"], &after["band"], |row| number(&row["level"]) > 0);
    out.each("UnlockBand", "bandId", bands);
    let zones = changed(&before["map"]["zone"], &after["map"]["zone"], Value::is_object);
    out.each("ZoneUnlock", "zoneId", zones);

    let old = by_quest(before);
    let new = by_quest(after);
    out.quests(data, &old, &new, &before["quest"]["complete"], &after["quest"]["complete"], completed_quests);
    out.track_collections(before, after, 1);
    for (&id, &state) in &new {
        if state == 0 && !old.contains_key(id) {
            out.track(3, &[id]);
        }
    }
    for id in changed(
        &before["dungeon"]["difficulty"],
        &after["dungeon"]["difficulty"],
        |row| flag(&row["state"]),
    ) {
        out.track(4, &[id]);
    }
    out.messages
}
