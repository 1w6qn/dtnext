use std::collections::BTreeMap;

use dtnext_rules_core::prelude::*;
use dtnext_state::ObjectRow;

use super::super::tables::read_season;
use super::{child, json_i64, json_str, main_map, ROOT, RUNE_FINISHED};
use crate::ConfigBlobs;

#[derive(Debug, Clone, Default)]
pub(in crate::game_modes::crisis) struct History {
    seasons: BTreeMap<String, Season>,
}

impl History {
    pub(in crate::game_modes::crisis) fn load(
        src: &ConfigBlobs,
        current: &str,
        active: Option<&Value>,
    ) -> Self {
        let mut seasons = BTreeMap::new();
        for file in ["cc1", "cc2", "cc3", "cc4", "cc5"] {
            if file != current {
                if let Some(doc) = read_season(src, file) {
                    seasons.extend(Season::load(&doc));
                }
            }
        }
        // 目录中的赛季 ID 可能重复，当前配置优先。
        seasons.extend(active.and_then(Season::load));
        Self { seasons }
    }

    pub(super) fn project(&self, state: &mut PlayerState) -> Value {
        let mut history = Map::new();
        for (id, archive) in &self.seasons {
            let Some(player) = state.object_row(&[ROOT, "seasons", id, "permanent"]) else {
                continue;
            };
            if player.get_bool("state") == Some(true) || player.get_i64_or_zero("state") > 0 {
                history.insert(id.clone(), archive.project(player));
            }
        }
        Value::Object(history)
    }
}

#[derive(Debug, Clone)]
struct Season {
    map_name: Value,
    dimensions: Value,
    runes: Vec<Rune>,
    comments: Vec<Value>,
}

#[derive(Debug, Clone)]
struct Rune {
    slot: String,
    storage: &'static str,
    display: Value,
}

impl Season {
    fn load(document: &Value) -> Option<(String, Self)> {
        let info = document.get("info")?;
        let id = json_str(info, "seasonId");
        let main = main_map(info)?;
        let stage = &info["mapStageDataMap"][main];
        let detail = &info["mapDetailDataMap"][main];
        let mut runes = Vec::new();
        for (slot, node) in detail["nodeDataMap"].as_object()? {
            let rune_id = json_str(node, "runeId");
            let Some(rune) = child(&detail["runeDataMap"], rune_id) else {
                continue;
            };
            let storage = if detail["dailyRuneUnlcokDataMap"].get(slot).is_some() {
                "exRunes"
            } else {
                "rune"
            };
            runes.push(Rune {
                slot: slot.clone(),
                storage,
                display: json!({
                    "runeId": rune_id, "runeIcon": rune["runeIcon"], "sortId": rune["sortId"],
                    "runeScoreSum": rune["score"],
                }),
            });
        }
        runes.sort_by_key(|rune| json_i64(&rune.display, "sortId"));
        let mut comments: Vec<_> = detail["commentDataMap"].object_values()
            .map(|comment| json!({
                "commentId": comment["id"], "desc": comment["desc"], "sortId": comment["sortId"],
            })).collect();
        comments.sort_by_key(|comment| json_i64(comment, "sortId"));
        let map_name = json!({
            "name": json_str(stage, "name").trim(),
            "code": json_str(stage, "code").trim(),
        });
        Some((
            id.to_owned(),
            Self {
                map_name,
                dimensions: detail["dimensionItemList"].clone(),
                runes,
                comments,
            },
        ))
    }

    fn project(&self, player: ObjectRow<'_>) -> Value {
        let runes: Vec<_> = self
            .runes
            .iter()
            .filter(|rune| {
                player
                    .member(rune.storage)
                    .and_then(|entries| entries.get_i64(&rune.slot))
                    == Some(RUNE_FINISHED)
            })
            .map(|rune| &rune.display)
            .collect();
        let unlocked = player.get_value("comment").unwrap_or_default();
        let unlocked = unlocked.as_array().map(Vec::as_slice).unwrap_or_default();
        let comments: Vec<_> = self
            .comments
            .iter()
            .filter(|comment| unlocked.contains(&comment["commentId"]))
            .collect();
        json!({
            "pMapName": self.map_name, "dimensions": self.dimensions,
            "runes": runes, "comments": comments,
        })
    }
}
