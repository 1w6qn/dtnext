use super::*;

const BASE_LEVELS: &[(i64, i64)] = &[
    (5, 2),
    (6, 3),
    (7, 12),
    (10, 11),
    (11, 11),
    (12, 5),
    (13, 9),
    (15, 9),
    (17, 5),
    (18, 11),
];

const SIDE_STORIES: &[(i64, &str, &str)] = &[
    (2, "sideline_xb2smy", "basenpc_xb2smy"),
    (3, "sideline_xb2tex", "basenpc_xb2tex"),
    (4, "sideline_xb2amy", "basenpc_xb2amy"),
];

pub(super) fn update(save: &mut Value, data: &Value, old: Vec<Value>) -> Result<Vec<Value>> {
    let complete = list(&save["quest"]["complete"]);
    let level = number(&save["base"]["level"]);
    let first_chapter_base = complete.contains(&json!("mainline1")) && level >= 5;
    let mut pending = BTreeMap::new();
    for entry in old {
        let Some(id) = entry["id"].as_str().map(str::to_owned) else {
            continue;
        };
        if data["questData"][&id]["questRouteParam"].is_null() {
            pending.insert(id, entry);
        }
    }
    if complete.contains(&json!("basenpcline")) {
        pending.retain(|id, _| data["questData"][id]["questLine"] != "basenpcline");
        return Ok(pending.into_values().collect());
    }

    let completed_sides = SIDE_STORIES
        .iter()
        .filter(|(_, story, _)| complete.contains(&json!(story)))
        .map(|(index, _, resident)| (*index, *resident))
        .collect::<BTreeMap<_, _>>();
    for &(index, resident) in &[
        (5, "basenpc_xb2cls"),
        (6, "basenpc_trademan"),
        (7, "basenpc_xb2ach"),
    ] {
        if BASE_LEVELS
            .iter()
            .any(|&(row, target)| row == index && level >= target)
        {
            add_trap(save, data, resident)?;
        }
    }
    for resident in completed_sides.values() {
        add_trap(save, data, resident)?;
    }
    if first_chapter_base {
        // 官服基地 5 级、第一幕完成的存档中，这三位访客同时在场。
        for id in [
            "basenpc_xbhung_enemy",
            "basenpc_xb2eltrsm_enemy",
            "basenpc_xb2mdrock_enemy",
        ] {
            if data["enemyNpcData"][id].is_object() {
                add_unique(&mut save["npc"]["base"]["enemy"], json!(id))?;
            }
        }
    }

    // 第 19 项只见于内容表。未确认触发条件的访客仅在样本或存档已有记录时计入。
    for (id, config) in rows(&data["questData"])? {
        if config["questLine"] != "basenpcline" {
            continue;
        }
        let Some(index) = id
            .strip_prefix("basenpcline_")
            .and_then(|s| s.parse::<i64>().ok())
        else {
            continue;
        };
        let base_target = BASE_LEVELS.iter().find(|(key, _)| *key == index);
        if base_target.is_none()
            && !SIDE_STORIES.iter().any(|(key, _, _)| *key == index)
            && !matches!(index, 1 | 8 | 9 | 14 | 16)
        {
            continue;
        }
        let entry = pending
            .entry(id.clone())
            .or_insert_with(|| json!({"id": id, "state": 0, "progress": [[0, 1]]}));
        let progress = if let Some((_, target)) = base_target {
            Some((level.clamp(0, *target), *target))
        } else if completed_sides.contains_key(&index) || index == 1 && first_chapter_base {
            Some((1, 1))
        } else {
            None
        };
        if let Some((current, target)) = progress {
            let current = current.max(number(&entry["progress"][0][0])).min(target);
            entry["progress"] = json!([[current, target]]);
            entry["state"] = json!(number(&entry["state"]).max(i64::from(current == target)));
        }
    }
    let mut quests = pending
        .iter()
        .filter(|(id, _)| data["questData"][id.as_str()]["questLine"] == "basenpcline")
        .peekable();
    if quests.peek().is_some() && quests.all(|(_, entry)| entry["state"] == 1) {
        add_unique(&mut save["quest"]["complete"], json!("basenpcline"))?;
        pending.retain(|id, _| data["questData"][id]["questLine"] != "basenpcline");
    }
    Ok(pending.into_values().collect())
}

fn add_trap(save: &mut Value, data: &Value, id: &str) -> Result<()> {
    let npc = &data["npcData"][id];
    if number(&npc["npcType"]) == 1
        && !list(&save["npc"]["base"]["trap"])
            .iter()
            .any(|entry| entry["id"] == id)
    {
        add_unique(
            &mut save["npc"]["base"]["trap"],
            json!({"id": id, "instId": npc["sortId"], "enable": true}),
        )?;
    }
    Ok(())
}
