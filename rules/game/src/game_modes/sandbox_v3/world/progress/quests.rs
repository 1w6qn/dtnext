mod base;

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context as _, Result};
use dtnext_rules_core::prelude::*;

use super::{add_unique, rows, string};
use crate::game_modes::sandbox::{flag, list, number, Context};

pub(super) const STORY_LINES: [&str; 7] = [
    "mainline1",
    "mainline2",
    "mainline3",
    "mainline4",
    "sideline_xb2smy",
    "sideline_xb2tex",
    "sideline_xb2amy",
];

enum LineProgress<'a> {
    Complete,
    Pending(Route<'a>),
}

struct Route<'a> {
    id: &'a str,
    node: &'a str,
    at_home: bool,
}

pub(super) fn record_home_dialogs(ctx: &mut Context<'_>) {
    let pending = list(&ctx.save["quest"]["pending"]);
    for entry in pending {
        let id = entry["id"].str_or_empty();
        let npc = quest_npc(id);
        let dialog_id = quest_dialog(id);
        if flag(&ctx.private["homeNpc"][&npc]["isFinished"]) || flag(&ctx.private["homeNpc"][&npc])
        {
            ctx.private["questDialogs"][dialog_id] = json!(true);
        }
    }
}

pub(in super::super) fn update_quests(
    save: &mut Value,
    data: &Value,
    private: &Value,
) -> Result<Vec<String>> {
    let mut quests: Vec<_> = rows(&data["questData"])?.values().collect();
    quests.sort_by_key(|row| number(&row["sortId"]));
    let home = string(&data["gameConst"], "basementNodeId")?;
    let base = number(&save["base"]["level"]);
    let old = std::mem::take(
        save["quest"]["pending"]
            .as_array_mut()
            .context("建设任务列表损坏")?,
    );
    clear_quest_npcs(save, &quests);

    let mut lines = BTreeMap::new();
    let mut finished = Vec::new();
    for row in quests {
        let id = string(row, "questId")?;
        let line = string(row, "questLine")?;
        if list(&save["quest"]["complete"]).contains(&json!(line)) {
            continue;
        }
        let Some(node) = row["questRouteParam"].as_str() else {
            continue;
        };
        if matches!(lines.get(line), Some(LineProgress::Pending(_))) {
            continue;
        }
        let route = Route {
            id,
            node,
            at_home: node == home,
        };
        if !route.is_complete(save, private, base) {
            lines.insert(line, LineProgress::Pending(route));
            continue;
        }
        lines.insert(line, LineProgress::Complete);
        if old
            .iter()
            .any(|entry| entry["id"] == id && number(&entry["state"]) == 0)
        {
            finished.push(id.to_owned());
        }
    }

    for (&line, progress) in &lines {
        if matches!(progress, LineProgress::Complete) {
            complete_line(save, data, line)?;
        }
    }
    rebuild_pending(save, data, old, lines, base)?;
    super::unlock_default_music(save, data)?;
    Ok(finished)
}

fn rebuild_pending(
    save: &mut Value,
    data: &Value,
    old: Vec<Value>,
    lines: BTreeMap<&str, LineProgress<'_>>,
    base: i64,
) -> Result<()> {
    let mut pending = base::update(save, data, old)?;
    for (line, progress) in lines {
        let LineProgress::Pending(route) = progress else {
            continue;
        };
        if !route.at_home && save["map"]["node"][route.node].is_null() {
            continue;
        }
        pending.push(route.pending_entry(base));
        route.add_npc(save, data, line)?;
    }
    pending.sort_by_key(|entry| {
        let row = &data["questData"][entry["id"].str_or_empty()];
        (row["questRouteParam"].is_string(), number(&row["sortId"]))
    });
    save["quest"]["pending"] = Value::Array(pending);
    Ok(())
}

fn clear_quest_npcs(save: &mut Value, quests: &[&Value]) {
    let Some(nodes) = save["npc"]["normal"].as_object_mut() else {
        return;
    };
    let managed: BTreeSet<_> = quests
        .iter()
        .filter_map(|row| row["questId"].as_str())
        .map(quest_npc)
        .collect();
    for entries in nodes.values_mut().filter_map(Value::as_array_mut) {
        entries.retain(|entry| entry["id"].as_str().is_none_or(|id| !managed.contains(id)));
    }
}

fn complete_line(save: &mut Value, data: &Value, line: &str) -> Result<()> {
    add_unique(&mut save["quest"]["complete"], json!(line))?;
    if let Some(index) = STORY_LINES.iter().position(|&story| story == line) {
        let archive = format!("story_{}", index + 1);
        if data["archiveQuestData"].get(&archive).is_some() {
            add_unique(&mut save["collect"]["complete"]["quest"], json!(archive))?;
        }
    }
    Ok(())
}

impl Route<'_> {
    fn is_complete(&self, save: &Value, private: &Value, base: i64) -> bool {
        if !self.at_home {
            return number(&save["map"]["node"][self.node]["state"]) >= 2;
        }
        if let Some(target) = quest_base_level(self.id) {
            return base >= target;
        }
        let dialog = quest_dialog(self.id);
        matches!(
            dialog,
            "mainline1_3a"
                | "mainline1_6"
                | "mainline2_7"
                | "mainline3_7"
                | "mainline4_7"
                | "xb2smy_avg"
                | "xb2amy_avg"
        ) && flag(&private["questDialogs"][dialog])
    }

    fn pending_entry(&self, base: i64) -> Value {
        let progress = quest_base_level(self.id).map_or_else(
            || json!([[0, 1]]),
            |level| json!([[1, 1], [base.min(level), level]]),
        );
        json!({"id": self.id, "state": 0, "progress": progress})
    }

    fn add_npc(&self, save: &mut Value, data: &Value, line: &str) -> Result<()> {
        let npc_id = quest_npc(self.id);
        let npc = &data["npcData"][&npc_id];
        if !npc.is_object() {
            return Ok(());
        }
        let inst_id = npc["sortId"].clone();
        if self.at_home
            && list(&save["npc"]["base"]["trap"])
                .iter()
                .any(|row| row["id"] == npc_id)
        {
            return Ok(());
        }
        let dialogs: Vec<_> = npc["dialogIds"]
            .object_entries()
            .filter_map(|(id, _)| id.parse::<i64>().ok())
            .collect();
        if save["npc"]["normal"][self.node].is_null() {
            save["npc"]["normal"][self.node] = json!([]);
        }
        add_unique(
            &mut save["npc"]["normal"][self.node],
            json!({
                "id": npc_id, "instId": inst_id, "enable": true,
                "badge": data["questLineData"][line]["questLineBadgeType"], "dialog": dialogs,
            }),
        )?;
        Ok(())
    }
}

fn quest_base_level(id: &str) -> Option<i64> {
    match id {
        "mainline1_4a" => Some(4),
        "mainline2_5" => Some(6),
        "mainline3_5" => Some(8),
        "mainline4_5" => Some(10),
        _ => None,
    }
}

fn quest_dialog(id: &str) -> &str {
    match id {
        "mainline1_avg" => "mainline1_6",
        "mainline2_avg" => "mainline2_7",
        "mainline3_avg" => "mainline3_7",
        "mainline4_avg" => "mainline4_7",
        id => id,
    }
}

fn quest_npc(id: &str) -> String {
    let dialog = quest_dialog(id);
    if let Some(chapter) = dialog.strip_prefix("mainline") {
        return format!("npc_main{chapter}");
    }
    match dialog {
        "sideline_xb2smy_1" => "npc_xb2smy".to_owned(),
        "sideline_xb2smy_2" => "npc_xb2smy2".to_owned(),
        "sideline_xb2tex_1" => "npc_branch2_1".to_owned(),
        "sideline_xb2tex_2" => "npc_branch2_2".to_owned(),
        "sideline_xb2amy_1" => "npc_branch3_1".to_owned(),
        "sideline_xb2amy_2" => "npc_branch3_2".to_owned(),
        "xb2smy_avg" => "basenpc_xb2smy".to_owned(),
        "xb2amy_avg" => "basenpc_xb2amy".to_owned(),
        _ => format!("npc_{dialog}"),
    }
}
