use std::collections::BTreeMap;

use anyhow::Result;
use dtnext_rules_core::prelude::*;

use super::{add_unique, list, number, rows};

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

struct Visitors {
    level: i64,
    first_chapter_base: bool,
    completed_sides: BTreeMap<i64, &'static str>,
}

pub(super) fn update(save: &mut Value, data: &Value, old: Vec<Value>) -> Result<Vec<Value>> {
    let complete = list(&save["quest"]["complete"]);
    let level = number(&save["base"]["level"]);
    let first_chapter_base = complete.contains(&json!("mainline1")) && level >= 5;
    let mut pending = retained_quests(data, old);
    if complete.contains(&json!("basenpcline")) {
        pending.retain(|id, _| data["questData"][id]["questLine"] != "basenpcline");
        return Ok(pending.into_values().collect());
    }

    let completed_sides = SIDE_STORIES
        .iter()
        .filter(|(_, story, _)| complete.contains(&json!(story)))
        .map(|(index, _, resident)| (*index, *resident))
        .collect::<BTreeMap<_, _>>();
    let visitors = Visitors {
        level,
        first_chapter_base,
        completed_sides,
    };
    visitors.add_residents(save, data)?;
    visitors.update_pending(save, data, &mut pending)?;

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

fn retained_quests(data: &Value, old: Vec<Value>) -> BTreeMap<String, Value> {
    let mut pending = BTreeMap::new();
    for entry in old {
        let Some(id) = entry["id"].as_str().map(str::to_owned) else {
            continue;
        };
        if data["questData"][&id]["questRouteParam"].is_null() {
            pending.insert(id, entry);
        }
    }
    pending
}

impl Visitors {
    fn add_residents(&self, save: &mut Value, data: &Value) -> Result<()> {
        for &(index, resident) in &[
            (5, "basenpc_xb2cls"),
            (6, "basenpc_trademan"),
            (7, "basenpc_xb2ach"),
        ] {
            if BASE_LEVELS
                .iter()
                .any(|&(row, target)| row == index && self.level >= target)
            {
                add_trap(save, data, resident)?;
            }
        }
        for resident in self.completed_sides.values() {
            add_trap(save, data, resident)?;
        }
        if self.first_chapter_base {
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
        Ok(())
    }

    fn update_pending(
        &self,
        save: &mut Value,
        data: &Value,
        pending: &mut BTreeMap<String, Value>,
    ) -> Result<()> {
        // 原包进驻评分表的 sortId 对应 basenpcline 序号。第 19 项机械师等
        // 无等级目标的访客用实际在场状态推进，不把排序号当作基地等级。
        let enemies = rows(&data["enemyNpcData"])?.iter().filter_map(|(npc, row)| {
            let score = &data["buildScoreData"][npc];
            (row["npcId"] == npc.as_str() && score["paramType"] == 4)
                .then(|| (number(&score["sortId"]), npc.as_str()))
        }).collect::<BTreeMap<_, _>>();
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
            let enemy = enemies.get(&index).copied();
            if base_target.is_none()
                && !SIDE_STORIES.iter().any(|(key, _, _)| *key == index)
                && index != 1
                && enemy.is_none()
            {
                continue;
            }
            let entry = pending
                .entry(id.clone())
                .or_insert_with(|| json!({"id": id, "state": 0, "progress": [[0, 1]]}));
            let progress = if let Some((_, target)) = base_target {
                Some((self.level.clamp(0, *target), *target))
            } else if self.completed_sides.contains_key(&index)
                || index == 1 && self.first_chapter_base
            {
                Some((1, 1))
            } else if let Some(npc) = enemy {
                let resident = list(&save["npc"]["base"]["enemy"]).iter().any(|id| id == npc);
                let complete = resident || entry["state"] == 1 || number(&entry["progress"][0][0]) >= 1;
                Some((i64::from(complete), 1))
            } else {
                None
            };
            if let Some((current, target)) = progress {
                let current = current.max(number(&entry["progress"][0][0])).min(target);
                entry["progress"] = json!([[current, target]]);
                entry["state"] = json!(number(&entry["state"]).max(i64::from(current == target)));
            }
            if let Some(npc) = enemy.filter(|_| entry["state"] == 1) {
                add_unique(&mut save["npc"]["base"]["enemy"], json!(npc))?;
            }
        }
        Ok(())
    }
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
