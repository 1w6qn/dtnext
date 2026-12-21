use dtnext_rules_core::tables::RLV2_TABLE;
use super::*;

fn entries(state: &mut PlayerState, path: &[&str]) -> Map<String, Value> {
    match state.get(path) {
        Some(Value::Object(rows)) => rows,
        _ => Map::new(),
    }
}

pub(super) fn load_stages(state: &mut PlayerState) -> HashMap<Arc<str>, i64> {
    state.object_rows(&["dungeon", "stages"]).into_iter().flatten()
        .map(|(id, row)| (Arc::clone(id), row.get_i64("state").unwrap_or(0))).collect()
}

pub(super) fn load_campaign_kills(state: &mut PlayerState) -> HashMap<String, i64> {
    entries(state, &["campaignsV2", "instances"]).into_iter()
        .map(|(id, entry)| (id, entry["maxKills"].i64_or_zero())).collect()
}

pub(super) fn load_char_stories(state: &mut PlayerState) -> HashMap<String, HashSet<Arc<str>>> {
    let mut out = HashMap::new();
    for char_id in state.object_keys(&["troop", "addon"]).unwrap_or_default() {
        let unlocked: HashSet<_> = state.object_rows(&["troop", "addon", &char_id, "story"])
            .into_iter().flatten()
            .filter(|(_, row)| row.get_i64("fts").unwrap_or(-1) > 0)
            .map(|(id, _)| Arc::clone(id))
            .collect();
        if !unlocked.is_empty() {
            out.insert(char_id, unlocked);
        }
    }
    out
}

pub(super) fn load_story_groups(state: &mut PlayerState) -> HashMap<String, HashSet<String>> {
    state.object_rows(&["storyreview", "groups"]).into_iter().flatten().map(|(group, row)| {
        let stories = row.get_value("stories").unwrap_or_default();
        let ids = stories.array_items().filter_map(|story| story.field_str("id").map(str::to_owned)).collect();
        (group.to_string(), ids)
    }).collect()
}

pub(super) fn load_item_times(state: &mut PlayerState) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    let mut load = |path: &[&str], field: Option<&str>| {
        for (id, row) in entries(state, path) {
            if let Some(ts) = field.map_or(&row, |key| &row[key]).as_i64() {
                out.insert(id, ts);
            }
        }
    };
    load(&["skin", "skinTs"], None);
    load(&["background", "bgs"], Some("unlock"));
    load(&["homeTheme", "themes"], Some("unlock"));
    load(&["avatar", "avatar_icon"], Some("ts"));
    load(&["building", "solution", "furnitureTs"], None);
    out
}

pub(super) fn load_crisis_points(state: &mut PlayerState) -> HashMap<String, (i64, i64)> {
    entries(state, &["crisis", "season"]).into_iter().map(|(id, row)| {
        let points = |key: &str| row[key]["point"].as_i64().unwrap_or(-1);
        (id, (points("permanent"), points("temporary")))
    }).collect()
}

#[derive(Default)]
pub(super) struct Rlv2Theme {
    pub(super) stage_sum: i64,
    pub(super) ending_modes: HashSet<String>,
    pub(super) ending_grade: HashMap<String, i64>,
    pub(super) relics_owned: i64,
    pub(super) team_rewards: i64,
    pub(super) bp_point: i64,
}

pub(super) fn load_rlv2(state: &mut PlayerState) -> HashMap<String, Rlv2Theme> {
    let mut out = HashMap::new();
    let Some(themes) = state.object_keys(&["rlv2", "outer"]) else {
        return out;
    };
    for theme in themes {
        let mut row = Rlv2Theme::default();
        if let Some(counts) = state.object_rows(&["rlv2", "outer", &theme, "record", "stageCnt"]) {
            row.stage_sum = counts.filter_map(|(_, value)| value.as_i64()).sum();
        }
        for mode in ["NORMAL", "MONTH_TEAM"] {
            if let Some(ids) = state.object_keys(&["rlv2", "outer", &theme, "record", "endingCnt", mode]) {
                row.ending_modes.extend(ids);
            }
        }
        let mut entry = Value::Null;
        if matches!(theme.as_str(), "rogue_2" | "rogue_4" | "rogue_6") {
            entry["record"] = state.get(&["rlv2", "outer", &theme, "record"]).unwrap_or_default();
        }
        if theme == "rogue_4" {
            if let Some(grade) = rlv2::sarkaz_best_normal_grade(&entry) {
                row.ending_grade.insert("NORMAL".into(), grade);
            }
        }
        if theme == "rogue_2" {
            if let Some(grade) = rlv2::caerula_best_normal_grade(&entry) {
                row.ending_grade.insert("NORMAL".into(), grade);
            }
        }
        if theme == "rogue_6" {
            for mode in ["NORMAL", "MONTH_TEAM"] {
                let endings = rlv2::blackstream_ending_clears(state, &entry, mode);
                if let Some(grade) = endings.values().map(|ending| ending.grade).max() {
                    row.ending_grade.insert(mode.into(), grade);
                }
                row.ending_modes.extend(endings.into_keys());
            }
        }
        if let Some(relics) = state.object_rows(&["rlv2", "outer", &theme, "collect", "relic"]) {
            row.relics_owned = relics
                .filter(|(_, item)| item.get_i64("state").or_else(|| item.as_i64()) == Some(2))
                .count() as i64;
        }
        row.team_rewards = state.object_len(&["rlv2", "outer", &theme, "monthTeam", "reward"])
            .unwrap_or(0) as i64;
        row.bp_point = state.get_i64_or_zero(&["rlv2", "outer", &theme, "bp", "point"]);
        out.insert(theme, row);
    }
    out
}

pub(super) fn rlv2_bp_level(pkg: &Package, theme: &str, point: i64) -> i64 {
    if point <= 0 {
        return 0;
    }
    pkg.record(RLV2_TABLE, "Details", theme).into_iter()
        .flat_map(|detail| detail.records("Milestones"))
        .filter(|item| item.i64("TokenNum").is_some_and(|n| (0..=point).contains(&n)))
        .filter_map(|item| item.i64("Level"))
        .fold(0, i64::max)
}

#[derive(Default, Clone)]
pub(super) struct CrisisV2Season {
    /// 主测试地单局各维历史最高分（`permanent.scoreSingle`）。
    pub(super) score_single: Vec<i64>,
    /// 主测试地最高总分那一局的完整分数组（`permanent.scoreTotal`）。
    pub(super) score_total: Vec<i64>,
    pub(super) permanent_challenge: HashSet<String>,
    pub(super) rune_pack: HashSet<String>,
    pub(super) reward_done: HashSet<String>,
    pub(super) temp_scores: HashMap<String, Vec<i64>>,
    pub(super) temp_challenge: HashMap<String, HashSet<String>>,
}

#[derive(Default, Clone)]
pub(super) struct CrisisV1Season {
    pub(super) tasks_done: HashSet<String>,
    pub(super) rune_levels: HashMap<String, i64>,
}

fn json_dims(value: &Value) -> Vec<i64> {
    value.array_items().map(JsonValueExt::i64_or_zero).collect()
}

fn collect_state_keys(entries: &Value) -> HashSet<String> {
    entries.object_entries()
        .filter(|(_, row)| row.field_i64("state").or_else(|| row.as_i64()).is_some_and(|n| n >= 1))
        .map(|(id, _)| id.clone()).collect()
}

pub(super) fn load_crisis_v2(state: &mut PlayerState) -> HashMap<String, CrisisV2Season> {
    entries(state, &["crisisV2", "seasons"]).into_iter().map(|(id, entry)| {
        let permanent = &entry["permanent"];
        let mut season = CrisisV2Season {
            score_single: json_dims(&permanent["scoreSingle"]),
            score_total: json_dims(&permanent["scoreTotal"]),
            permanent_challenge: collect_state_keys(&permanent["challenge"]),
            rune_pack: collect_state_keys(&permanent["runePack"]),
            reward_done: collect_state_keys(&permanent["reward"]),
            ..Default::default()
        };
        // 只有最佳总分那一局时，它的任一维也可证明该维曾达成；反向不能把分维最高拼成单局。
        if season.score_single.is_empty() {
            season.score_single = season.score_total.clone();
        }
        for (map_id, map) in entry["temporary"].object_entries() {
            season.temp_scores.insert(map_id.clone(), json_dims(&map["scoreTotal"]));
            season.temp_challenge.insert(map_id.clone(), collect_state_keys(&map["challenge"]));
        }
        (id, season)
    }).collect()
}

pub(super) fn load_crisis_v1(state: &mut PlayerState) -> HashMap<String, CrisisV1Season> {
    entries(state, &["crisis", "season"]).into_iter().map(|(id, entry)| {
        let permanent = &entry["permanent"];
        let tasks_done = permanent["challenge"]["taskList"].object_entries()
            .filter(|(_, task)| task.field_i64("rts").is_some_and(|ts| ts >= 0))
            .map(|(id, _)| id.clone()).collect();
        let rune_levels = permanent["rune"].object_entries()
            .map(|(id, level)| (id.clone(), level.i64_or_zero())).collect();
        (id, CrisisV1Season { tasks_done, rune_levels })
    }).collect()
}

pub(super) fn load_tower_best(state: &mut PlayerState) -> HashMap<String, (i64, i64)> {
    entries(state, &["tower", "outer", "towers"]).into_iter()
        .map(|(id, row)| (id, (row["best"].i64_or_zero(), row["hardBest"].i64_or_zero()))).collect()
}

pub(super) fn load_no_mistake(state: &mut PlayerState) -> HashSet<String> {
    entries(state, &[ext::EXT, "tower", "noMistake"]).into_iter()
        .filter_map(|(id, value)| (value.as_i64() == Some(1)).then_some(id)).collect()
}

pub(super) fn claimed_missions(state: &mut PlayerState) -> HashSet<String> {
    let mut out = HashSet::new();
    for bucket in state.object_keys(&["mission", "missions"]).unwrap_or_default() {
        let rows = state.object_rows(&["mission", "missions", &bucket]);
        out.extend(rows.into_iter().flatten()
            .filter(|(_, row)| row.get_i64("state") == Some(3))
            .map(|(id, _)| id.to_string()));
    }
    out
}
