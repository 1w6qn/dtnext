//! 生息演算的响应通知，按同一请求提交前后的玩法状态生成。
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

fn number(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}
fn flag(v: &Value) -> bool {
    v.as_bool().unwrap_or_else(|| number(v) > 0)
}
fn members(v: &Value) -> impl Iterator<Item = (&str, &Value)> {
    v.as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.as_str(), v))
}
fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn ids(v: &Value) -> BTreeSet<&str> {
    rows(v).filter_map(Value::as_str).collect()
}
fn newly<'a>(a: &Value, b: &'a Value) -> Vec<&'a str> {
    let before = ids(a);
    ids(b)
        .into_iter()
        .filter(|id| !before.contains(id))
        .collect()
}
fn changed<'a>(a: &Value, b: &'a Value, eligible: impl Fn(&Value) -> bool) -> Vec<&'a str> {
    let mut keys: Vec<_> = members(b)
        .filter_map(|(id, value)| (eligible(value) && !eligible(&a[id])).then_some(id))
        .collect();
    keys.sort_unstable();
    keys
}
fn message(path: &str, payload: Value) -> Value {
    json!({"path":path,"payload":payload})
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

fn each(
    out: &mut Vec<Value>,
    path: &str,
    topic: &str,
    field: &str,
    ids: impl IntoIterator<Item = impl AsRef<str>>,
) {
    for id in ids {
        let id = id.as_ref();
        if !id.is_empty() {
            out.push(message(path, json!({"topicId":topic,(field):id})));
        }
    }
}
fn track(out: &mut Vec<Value>, path: &str, topic: &str, code: i64, extra: &[&str]) {
    out.push(message(
        path,
        json!({"topicId":topic,"trackType":code,"extraInfos":extra}),
    ));
}

fn progress_done(v: &Value) -> bool {
    let goal = number(&v[1]);
    goal > 0 && number(&v[0]) >= goal
}
fn array_at<'a>(save: &'a Value, path: &str) -> &'a Value {
    save.pointer(path).unwrap_or(&Value::Null)
}
fn by_quest(v: &Value) -> BTreeMap<&str, i64> {
    rows(&v["quest"]["pending"])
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
) -> Vec<&'a str> {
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
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub(super) fn v2(
    topic: &str,
    data: &Value,
    before: &Value,
    after: &Value,
    new_game: bool,
    closing_rift: bool,
) -> Vec<Value> {
    let mut out = Vec::new();
    let achievements = newly(
        array_at(before, "/collect/complete/achievement"),
        array_at(after, "/collect/complete/achievement"),
    );
    each(
        &mut out,
        "sandboxV2Achievement",
        topic,
        "achievementId",
        achievements,
    );

    let mut recipes = changed(
        &before["build"]["book"],
        &after["build"]["book"],
        Value::is_number,
    );
    if new_game {
        recipes.retain(|id| data["craftItemData"][*id]["buildingUnlockDesc"] != "初始解锁");
    }
    if !recipes.is_empty() {
        out.push(message(
            "sandboxV2BuildRecipe",
            json!({"topicId":topic,"items":recipes}),
        ));
        for id in &recipes {
            track(&mut out, "sandboxV2Track", topic, 6, &[id]);
        }
    }
    let foods = changed(
        &before["cook"]["book"],
        &after["cook"]["book"],
        Value::is_number,
    );
    each(
        &mut out,
        "sandboxV2CookRecipe",
        topic,
        "itemId",
        foods.iter().copied(),
    );
    for id in foods {
        track(&mut out, "sandboxV2Track", topic, 8, &[id]);
    }

    let old = by_quest(before);
    let new = by_quest(after);
    each(
        &mut out,
        "sandboxV2QuestLineStart",
        topic,
        "questLineId",
        started_lines(data, &old, &new, &before["quest"]["complete"]),
    );
    each(
        &mut out,
        "sandboxV2QuestFinish",
        topic,
        "questId",
        new.iter().filter_map(|(id, state)| {
            (*state > 0 && old.get(id).copied().unwrap_or(0) == 0).then_some(*id)
        }),
    );
    each(
        &mut out,
        "sandboxV2QuestLineFinish",
        topic,
        "questLineId",
        newly(&before["quest"]["complete"], &after["quest"]["complete"]),
    );
    each(
        &mut out,
        "sandboxV2ZoneUnlock",
        topic,
        "zoneId",
        changed(
            &before["main"]["map"]["zone"],
            &after["main"]["map"]["zone"],
            |row| flag(&row["state"]),
        ),
    );

    let new_rift = &after["riftInfo"];
    let prev_rift = &before["riftInfo"];
    let res = &new_rift["reservation"];
    let previous_res = &prev_rift["reservation"];
    let game = &new_rift["gameInfo"];
    let previous_game = &prev_rift["gameInfo"];
    let entering =
        game.is_object() && (!previous_game.is_object() || previous_res["instId"] != res["instId"]);
    let target = |row: &Value, field: &str| row[field].as_str().unwrap_or_default().to_owned();
    if entering {
        each(
            &mut out,
            "sandboxV2RiftMainStart",
            topic,
            "targetId",
            [target(res, "mainTarget")],
        );
    } else if game.is_object() && previous_game.is_object() {
        let main_done = progress_done(&game["mainProgress"]) && !flag(&game["mainFail"]);
        let old_done =
            progress_done(&previous_game["mainProgress"]) && !flag(&previous_game["mainFail"]);
        if main_done && !old_done {
            each(
                &mut out,
                "sandboxV2RiftMainFinish",
                topic,
                "targetId",
                [target(res, "mainTarget")],
            );
        }
        if !main_done
            && !old_done
            && number(&previous_game["status"]) == 0
            && !flag(&previous_game["mainFail"])
            && (flag(&game["mainFail"]) || number(&game["status"]) > 0)
        {
            each(
                &mut out,
                "sandboxV2RiftMainFail",
                topic,
                "targetId",
                [target(res, "mainTarget")],
            );
        }
        if progress_done(&game["subProgress"]) && !progress_done(&previous_game["subProgress"]) {
            each(
                &mut out,
                "sandboxV2RiftSubFinish",
                topic,
                "targetId",
                [target(res, "subTarget")],
            );
        }
    } else if closing_rift
        && previous_game.is_object()
        && !game.is_object()
        && number(&previous_game["status"]) == 0
        && !flag(&previous_game["mainFail"])
        && !progress_done(&previous_game["mainProgress"])
    {
        each(
            &mut out,
            "sandboxV2RiftMainFail",
            topic,
            "targetId",
            [target(previous_res, "mainTarget")],
        );
    }

    let challenge = |save: &Value| {
        let conditions = &save["challenge"]["unlock"];
        flag(&save["challenge"]["hasSettleDayDoc"])
            && progress_done(&conditions["challenge_unlock_1"])
            && progress_done(&conditions["challenge_unlock_2"])
    };
    if flag(&data["basicConst"]["isChallengeOpen"]) && challenge(after) && !challenge(before) {
        out.push(message(
            "sandboxV2UnlockChallengeMode",
            json!({"topicId":topic}),
        ));
    }

    let track2 = |out: &mut Vec<Value>, code, extra: &[&str]| {
        track(out, "sandboxV2Track", topic, code, extra)
    };
    if members(&new_rift["difficultyLvMax"])
        .any(|(id, v)| number(v) > number(&prev_rift["difficultyLvMax"][id]))
    {
        track2(&mut out, 1, &[]);
    }
    for (path, code) in [("/shop/unlock", 2), ("/supply/unlock", 4)] {
        if flag(array_at(after, path)) && !flag(array_at(before, path)) {
            track2(&mut out, code, &[]);
        }
    }
    let shop_a = &before["shop"];
    let shop_b = &after["shop"];
    if (shop_a["day"] != shop_b["day"] || shop_a["slots"] != shop_b["slots"])
        && rows(&shop_b["slots"]).any(|row| {
            row["price"].is_number()
                && !rows(&shop_a["slots"]).any(|old| {
                    old["id"] == row["id"]
                        && old["price"] == row["price"]
                        && shop_a["day"] == shop_b["day"]
                })
        })
    {
        track2(&mut out, 3, &[]);
    }
    if flag(&before["supply"]["unlock"])
        && number(&after["supply"]["slotCnt"]) > number(&before["supply"]["slotCnt"])
    {
        track2(&mut out, 5, &[]);
    }
    for id in newly(&before["bank"]["book"], &after["bank"]["book"]) {
        track2(&mut out, 7, &[id]);
    }
    if number(&after["base"]["baseLv"]) > number(&before["base"]["baseLv"]) {
        track2(&mut out, 9, &[]);
    }
    for (key, code) in [("quest", 10), ("music", 11)] {
        for id in newly(
            &before["collect"]["complete"][key],
            &after["collect"]["complete"][key],
        ) {
            track2(&mut out, code, &[id]);
        }
    }
    out
}

pub(super) fn v3(
    topic: &str,
    data: &Value,
    before: &Value,
    after: &Value,
    completed_quests: &[String],
) -> Vec<Value> {
    let mut out = Vec::new();
    for (key, path, field) in [("achievement", "sandboxV3Achievement", "achievementId")] {
        each(
            &mut out,
            path,
            topic,
            field,
            newly(
                &before["collect"]["complete"][key],
                &after["collect"]["complete"][key],
            ),
        );
    }
    each(
        &mut out,
        "sandboxV3HomeShopGoodUnlock",
        topic,
        "goodId",
        changed(
            &before["base"]["shop"]["good"],
            &after["base"]["shop"]["good"],
            Value::is_object,
        ),
    );
    each(
        &mut out,
        "sandboxV3UnlockBand",
        topic,
        "bandId",
        changed(&before["band"], &after["band"], |row| {
            number(&row["level"]) > 0
        }),
    );
    each(
        &mut out,
        "sandboxV3ZoneUnlock",
        topic,
        "zoneId",
        changed(
            &before["map"]["zone"],
            &after["map"]["zone"],
            Value::is_object,
        ),
    );

    let old = by_quest(before);
    let new = by_quest(after);
    each(
        &mut out,
        "sandboxV3QuestLineStart",
        topic,
        "questLineId",
        started_lines(data, &old, &new, &before["quest"]["complete"]),
    );
    let finished_lines = newly(&before["quest"]["complete"], &after["quest"]["complete"]);
    // The parallel base story removes its steps as soon as the whole line completes.
    let removed_base_steps = old.iter().filter_map(|(&id, &state)| {
        (state == 0
            && !new.contains_key(id)
            && finished_lines.contains(&"basenpcline")
            && quest_line(data, id) == Some("basenpcline"))
        .then_some(id)
    });
    let finish: BTreeSet<_> = completed_quests
        .iter()
        .map(String::as_str)
        .chain(removed_base_steps)
        .chain(new.iter().filter_map(|(id, state)| {
            (*state > 0 && old.get(id).copied().unwrap_or(0) == 0).then_some(*id)
        }))
        .collect();
    each(&mut out, "sandboxV3QuestFinish", topic, "questId", finish);
    each(
        &mut out,
        "sandboxV3QuestLineFinish",
        topic,
        "questLineId",
        finished_lines,
    );

    let track3 = |out: &mut Vec<Value>, code, extra: &[&str]| {
        track(out, "sandboxV3Track", topic, code, extra)
    };
    for (key, code) in [("quest", 1), ("music", 2)] {
        for id in newly(
            &before["collect"]["complete"][key],
            &after["collect"]["complete"][key],
        ) {
            track3(&mut out, code, &[id]);
        }
    }
    for (&id, &state) in &new {
        if state == 0 && !old.contains_key(id) {
            track3(&mut out, 3, &[id]);
        }
    }
    for id in changed(
        &before["dungeon"]["difficulty"],
        &after["dungeon"]["difficulty"],
        |row| flag(&row["state"]),
    ) {
        track3(&mut out, 4, &[id]);
    }
    out
}
