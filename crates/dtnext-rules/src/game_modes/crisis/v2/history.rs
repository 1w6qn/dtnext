use super::*;

#[derive(Debug, Clone)]
pub(in crate::game_modes::crisis) struct Season {
    map_name: Value,
    dimensions: Value,
    runes: Vec<(String, Value)>,
    extra: BTreeSet<String>,
    comments: Vec<Value>,
}

pub(in crate::game_modes::crisis) fn load(info: &Value) -> Option<(String, Season)> {
    let id = json_str(info, "seasonId");
    let main = main_map(info)?;
    let stage = &info["mapStageDataMap"][main];
    let detail = &info["mapDetailDataMap"][main];
    let runes = detail["nodeDataMap"]
        .as_object()?
        .iter()
        .filter_map(|(slot, node)| {
            let rune_id = json_str(node, "runeId");
            let rune = child(&detail["runeDataMap"], rune_id)?;
            Some((
                slot.clone(),
                json!({
                    "runeId": rune_id, "runeIcon": rune["runeIcon"], "sortId": rune["sortId"],
                    "runeScoreSum": rune["score"],
                }),
            ))
        })
        .collect();
    let comments = detail["commentDataMap"].object_values()
        .map(|comment| {
            json!({
                "commentId": comment["id"], "desc": comment["desc"], "sortId": comment["sortId"],
            })
        })
        .collect();
    let extra = detail["dailyRuneUnlcokDataMap"]
        .as_object()
        .into_iter()
        .flat_map(|entries| entries.keys())
        .cloned()
        .collect();
    Some((
        id.to_owned(),
        Season {
            map_name: json!({"name": json_str(stage, "name").trim(), "code": json_str(stage, "code").trim()}),
            dimensions: detail["dimensionItemList"].clone(),
            runes,
            extra,
            comments,
        },
    ))
}

impl Season {
    pub(super) fn project(&self, player: dtnext_state::ObjectRow<'_>) -> Value {
        let mut runes = Vec::new();
        for (slot, rune) in &self.runes {
            let storage = if self.extra.contains(slot) {
                "exRunes"
            } else {
                "rune"
            };
            if player.member(storage).and_then(|runes| runes.get_i64(slot)) == Some(RUNE_FINISHED) {
                runes.push(rune);
            }
        }
        runes.sort_by_key(|rune| json_i64(rune, "sortId"));
        let unlocked = player.get_value("comment").unwrap_or_default();
        let unlocked = unlocked.as_array().map(Vec::as_slice).unwrap_or_default();
        let mut comments = self
            .comments
            .iter()
            .filter(|comment| unlocked.contains(&comment["commentId"]))
            .collect::<Vec<_>>();
        comments.sort_by_key(|comment| json_i64(comment, "sortId"));
        json!({
            "pMapName": self.map_name, "dimensions": self.dimensions,
            "runes": runes, "comments": comments,
        })
    }
}
