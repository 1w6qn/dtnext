//! 勋章回算所需的关卡、收藏与玩法存档快照。

use super::*;

pub(super) fn load_stages(state: &mut PlayerState) -> HashMap<Arc<str>, i64> {
    let Some(rows) = state.object_rows(&["dungeon", "stages"]) else {
        return HashMap::new();
    };
    rows.map(|(id, row)| (Arc::clone(id), row.get_i64("state").unwrap_or(0))).collect()
}

pub(super) fn load_campaign_kills(state: &mut PlayerState) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    let Some(Value::Object(map)) = state.get(&["campaignsV2", "instances"]) else {
        return out;
    };
    for (camp_id, entry) in map {
        out.insert(
            camp_id,
            entry.get("maxKills").and_then(Value::as_i64).unwrap_or(0),
        );
    }
    out
}

/// 已解锁的干员密录：`troop.addon.<charId>.story.<storyId>.fts > 0`。
pub(super) fn load_char_stories(state: &mut PlayerState) -> HashMap<String, HashSet<Arc<str>>> {
    let mut out = HashMap::new();
    let Some(char_ids) = state.object_keys(&["troop", "addon"]) else {
        return out;
    };
    for char_id in char_ids {
        let Some(rows) = state.object_rows(&["troop", "addon", &char_id, "story"]) else {
            continue;
        };
        let unlocked: HashSet<_> = rows
            .filter(|(_, row)| row.get_i64("fts").unwrap_or(-1) > 0)
            .map(|(id, _)| Arc::clone(id))
            .collect();
        if !unlocked.is_empty() {
            out.insert(char_id, unlocked);
        }
    }
    out
}

/// 已解锁剧情 id：`storyreview.groups.<group>.stories[].id`，同一剧情只计一次。
pub(super) fn load_story_groups(state: &mut PlayerState) -> HashMap<String, HashSet<String>> {
    let mut out = HashMap::new();
    let Some(groups) = state.object_keys(&["storyreview", "groups"]) else {
        return out;
    };
    for group in groups {
        let ids = match state.get(&["storyreview", "groups", group.as_str(), "stories"]) {
            Some(Value::Array(stories)) => stories
                .into_iter()
                .filter_map(|story| story.get("id").and_then(Value::as_str).map(str::to_string))
                .collect(),
            _ => HashSet::new(),
        };
        out.insert(group, ids);
    }
    out
}

/// 限时获得类勋章所需的物品获得时间。
pub(super) fn load_item_times(state: &mut PlayerState) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    if let Some(Value::Object(map)) = state.get(&["skin", "skinTs"]) {
        for (id, value) in map {
            if let Some(ts) = value.as_i64() {
                out.insert(id, ts);
            }
        }
    }
    if let Some(Value::Object(map)) = state.get(&["background", "bgs"]) {
        for (id, entry) in map {
            if let Some(ts) = entry.get("unlock").and_then(Value::as_i64) {
                out.insert(id, ts);
            }
        }
    }
    if let Some(Value::Object(map)) = state.get(&["homeTheme", "themes"]) {
        for (id, entry) in map {
            if let Some(ts) = entry.get("unlock").and_then(Value::as_i64) {
                out.insert(id, ts);
            }
        }
    }
    if let Some(Value::Object(map)) = state.get(&["avatar", "avatar_icon"]) {
        for (id, entry) in map {
            if let Some(ts) = entry.get("ts").and_then(Value::as_i64) {
                out.insert(id, ts);
            }
        }
    }
    if let Some(Value::Object(map)) = state.get(&["building", "solution", "furnitureTs"]) {
        for (id, value) in map {
            if let Some(ts) = value.as_i64() {
                out.insert(id, ts);
            }
        }
    }
    out
}

/// 危机合约各赛季的分数：`crisis.season.<season>.{permanent,temporary}.point`。
pub(super) fn load_crisis_points(state: &mut PlayerState) -> HashMap<String, (i64, i64)> {
    let mut out = HashMap::new();
    let Some(Value::Object(map)) = state.get(&["crisis", "season"]) else {
        return out;
    };
    for (season_id, entry) in map {
        let permanent = entry
            .get("permanent")
            .and_then(|value| value.get("point"))
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        let temporary = entry
            .get("temporary")
            .and_then(|value| value.get("point"))
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        out.insert(season_id, (permanent, temporary));
    }
    out
}

/// 集成战略（rlv2）一个主题里本仓需要回算的部分。
#[derive(Default)]
pub(super) struct Rlv2Theme {
    /// `record.stageCnt` 各关通关次数合计（Rlv2PassNode）。
    pub(super) stage_sum: i64,
    /// `record.endingCnt` 常规/实践者列表两模式下已达成结局 id 的去重并集（Rlv2EndingCollect）。
    pub(super) ending_modes: HashSet<String>,
    pub(super) ending_grade: HashMap<String, i64>,
    /// `collect.relic` 里 state == 2（已收藏）的收藏品数（Rlv2CollectRelic）。
    pub(super) relics_owned: i64,
    /// `monthTeam.reward` 的委托报酬键数（Rlv2GetTeamReward）。
    pub(super) team_rewards: i64,
    /// `bp.point` 源流堆栈累积点数（Rlv2BpLevel；等级由内容表 milestones 阈值换算）。
    pub(super) bp_point: i64,
}

/// 集成战略各主题快照：`rlv2.outer.<theme>.*`（官方 PlayerRlv2Outer 的只读回算）。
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
        // 结局等级沿用各主题的判定，只展开它们读取的 record。
        let mut entry = Value::Null;
        if matches!(theme.as_str(), "rogue_2" | "rogue_4" | "rogue_6") {
            entry["record"] = state.get(&["rlv2", "outer", &theme, "record"]).unwrap_or_default();
        }
        if theme == "rogue_4" {
            if let Some(grade) = crate::rlv2::sarkaz::progress::best_normal_grade(&entry) {
                row.ending_grade.insert("NORMAL".into(), grade);
            }
        }
        if theme == "rogue_2" {
            if let Some(grade) = crate::rlv2::caerula::progress::best_normal_grade(&entry) {
                row.ending_grade.insert("NORMAL".into(), grade);
            }
        }
        if theme == "rogue_6" {
            for mode in ["NORMAL", "MONTH_TEAM"] {
                let endings = crate::rlv2::blackstream::progress::ending_clears(state, &entry, mode);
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
        row.bp_point = state.get_i64(&["rlv2", "outer", &theme, "bp", "point"]).unwrap_or(0);
        out.insert(theme, row);
    }
    out
}

/// 源流堆栈点数 → 等级：`roguelike_topic_table.details.<theme>.milestones[].{level,tokenNum}`
/// 里 tokenNum 不超过该点数的最高 level（官服档校验：奖励键数 == 换算等级，155/170/155/140）。
pub(super) fn rlv2_bp_level(pkg: &Package, theme: &str, point: i64) -> i64 {
    if point <= 0 {
        return 0;
    }
    let Some(detail) = pkg.record("roguelike_topic_table", "Details", theme) else {
        return 0;
    };
    let Some(milestones) = detail.list("Milestones") else {
        return 0;
    };
    let mut level = 0;
    for index in 0..milestones.len() {
        let Some(item) = milestones.table(index) else {
            continue;
        };
        let threshold = item.i64("TokenNum").unwrap_or(-1);
        let candidate = item.i64("Level").unwrap_or(-1);
        if threshold >= 0 && threshold <= point && candidate > level {
            level = candidate;
        }
    }
    level
}

/// 危机合约 V2 一个赛季里本仓需要回算的部分。
#[derive(Default, Clone)]
pub(super) struct CrisisV2Season {
    /// 主测试地单局各维历史最高分（`permanent.scoreSingle`）。
    pub(super) score_single: Vec<i64>,
    /// 主测试地最高总分那一局的完整分数组（`permanent.scoreTotal`）。
    pub(super) score_total: Vec<i64>,
    /// 常驻地已达成（state ≥ 1）的挑战节点键 / 指标集键 / 奖励节点键。
    pub(super) permanent_challenge: HashSet<String>,
    pub(super) rune_pack: HashSet<String>,
    pub(super) reward_done: HashSet<String>,
    /// 轮换地图 id → 该图历史最高各维分（`temporary.<mapId>.scoreTotal`）。
    pub(super) temp_scores: HashMap<String, Vec<i64>>,
    /// 轮换地图 id → 已达成挑战节点键（`temporary.<mapId>.challenge`）。
    pub(super) temp_challenge: HashMap<String, HashSet<String>>,
}

/// 危机合约 V1 一个赛季里本仓需要回算的部分。
#[derive(Default, Clone)]
pub(super) struct CrisisV1Season {
    /// 已领取的常驻任务 id（`permanent.challenge.taskList.<id>.fts > 0`）。
    pub(super) tasks_done: HashSet<String>,
    /// 永久词条 id → 已解锁等级（`permanent.rune`；0/1/2/3）。
    pub(super) rune_levels: HashMap<String, i64>,
}

fn json_dims(value: Option<&Value>) -> Vec<i64> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| item.as_i64().unwrap_or(0))
                .collect()
        })
        .unwrap_or_default()
}

/// 节点类记录（值为数字或 `{state}`）里 state ≥ 1 的键集合。
fn collect_state_keys(entries: Option<&Value>) -> HashSet<String> {
    let mut out = HashSet::new();
    let Some(Value::Object(entries)) = entries else {
        return out;
    };
    for (key, value) in entries {
        let state = value
            .get("state")
            .and_then(Value::as_i64)
            .or_else(|| value.as_i64())
            .unwrap_or(0);
        if state >= 1 {
            out.insert(key.clone());
        }
    }
    out
}

/// 危机合约 V2 存档快照：赛季 id → 常驻地分数/节点、轮换地图分数/节点。
pub(super) fn load_crisis_v2(state: &mut PlayerState) -> HashMap<String, CrisisV2Season> {
    let mut out = HashMap::new();
    let Some(Value::Object(seasons)) = state.get(&["crisisV2", "seasons"]) else {
        return out;
    };
    for (season_id, entry) in seasons {
        let permanent = entry.get("permanent");
        let mut season = CrisisV2Season {
            score_single: json_dims(permanent.and_then(|p| p.get("scoreSingle"))),
            score_total: json_dims(permanent.and_then(|p| p.get("scoreTotal"))),
            permanent_challenge: collect_state_keys(permanent.and_then(|p| p.get("challenge"))),
            rune_pack: collect_state_keys(permanent.and_then(|p| p.get("runePack"))),
            reward_done: collect_state_keys(permanent.and_then(|p| p.get("reward"))),
            ..Default::default()
        };
        // 只有最佳总分那一局时，它的任一维也可证明该维曾达成；反向不能把分维最高拼成单局。
        if season.score_single.is_empty() {
            season.score_single = json_dims(permanent.and_then(|p| p.get("scoreTotal")));
        }
        if let Some(Value::Object(temp)) = entry.get("temporary") {
            for (map_id, map) in temp {
                season
                    .temp_scores
                    .insert(map_id.clone(), json_dims(map.get("scoreTotal")));
                season
                    .temp_challenge
                    .insert(map_id.clone(), collect_state_keys(map.get("challenge")));
            }
        }
        out.insert(season_id, season);
    }
    out
}

/// 危机合约 V1 存档快照：赛季 id → 常驻任务领奖集合、永久词条状态。
pub(super) fn load_crisis_v1(state: &mut PlayerState) -> HashMap<String, CrisisV1Season> {
    let mut out = HashMap::new();
    let Some(Value::Object(seasons)) = state.get(&["crisis", "season"]) else {
        return out;
    };
    for (season_id, entry) in seasons {
        let permanent = entry.get("permanent");
        let mut season = CrisisV1Season::default();
        // 任务与词条都挂在 permanent.challenge / permanent.rune 下（不是 season 顶层）。
        if let Some(Value::Object(tasks)) = permanent
            .and_then(|p| p.get("challenge"))
            .and_then(|c| c.get("taskList"))
        {
            for (task_id, task) in tasks {
                if task.get("rts").and_then(Value::as_i64).unwrap_or(-1) >= 0 {
                    season.tasks_done.insert(task_id.clone());
                }
            }
        }
        if let Some(Value::Object(runes)) = permanent.and_then(|p| p.get("rune")) {
            for (rune_id, level) in runes {
                season
                    .rune_levels
                    .insert(rune_id.clone(), level.as_i64().unwrap_or(0));
            }
        }
        out.insert(season_id, season);
    }
    out
}

/// V2 赛季 id → 主测试地地图 id：指标集（pack_）与奖励节点（reward_）只存在于主测试地，
/// 勋章节点清单里出现这两类键的节点前缀即该赛季的主测试地。
pub(super) fn crisis_v2_permanent_maps(defs: &[MedalDef]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for def in defs {
        if def.template != "CrisisV2NodeSome" {
            continue;
        }
        let season_id = def.params.first().map(String::as_str).unwrap_or("");
        let nodes = def.params.get(1).map(String::as_str).unwrap_or("");
        if season_id.is_empty() || nodes.is_empty() {
            continue;
        }
        for node in nodes.split(';') {
            let Some((map_id, key)) = node.split_once('^') else {
                continue;
            };
            if key.starts_with("pack_") || key.starts_with("reward_") {
                out.entry(season_id.to_string())
                    .or_insert_with(|| map_id.to_string());
            }
        }
    }
    out
}

/// 内容包里每座塔的层数：(普通 Levels, 困难 HardLevels)。
pub(super) fn load_tower_levels(pkg: &Package) -> HashMap<String, (i64, i64)> {
    let mut out = HashMap::new();
    let Some(tower_ids) = pkg.keys(TOWER_TABLE, TOWER_CONTAINER) else {
        return out;
    };
    for tower_id in tower_ids {
        let Some(record) = pkg.record(TOWER_TABLE, TOWER_CONTAINER, &tower_id) else {
            continue;
        };
        let normal = record
            .list("Levels")
            .map(|list| list.len() as i64)
            .unwrap_or(0);
        let hard = record
            .list("HardLevels")
            .map(|list| list.len() as i64)
            .unwrap_or(0);
        out.insert(tower_id, (normal, hard));
    }
    out
}

/// 存档里的每座塔进度：`tower.outer.towers.<id>.{best, hardBest}`。
pub(super) fn load_tower_best(state: &mut PlayerState) -> HashMap<String, (i64, i64)> {
    let mut out = HashMap::new();
    let Some(Value::Object(map)) = state.get(&["tower", "outer", "towers"]) else {
        return out;
    };
    for (tower_id, entry) in map {
        let best = entry.get("best").and_then(Value::as_i64).unwrap_or(0);
        let hard_best = entry.get("hardBest").and_then(Value::as_i64).unwrap_or(0);
        out.insert(tower_id, (best, hard_best));
    }
    out
}

/// 已完成「无失误通关」的塔（`dnExt.tower.noMistake.<towerId>`；服务端专用分区）。
pub(super) fn load_no_mistake(state: &mut PlayerState) -> HashSet<String> {
    let mut out = HashSet::new();
    let Some(Value::Object(map)) = crate::ext::ext_get(state, &["tower", "noMistake"]) else {
        return out;
    };
    for (tower_id, value) in map {
        if value.as_i64().unwrap_or(0) == 1 {
            out.insert(tower_id);
        }
    }
    out
}

pub(super) fn claimed_missions(state: &mut PlayerState) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let Some(buckets) = state.object_keys(&["mission", "missions"]) else {
        return out;
    };
    for bucket in buckets {
        let Some(rows) = state.object_rows(&["mission", "missions", bucket.as_str()]) else {
            continue;
        };
        for (id, row) in rows {
            if row.get_i64("state") == Some(3) {
                out.insert(id.to_string());
            }
        }
    }
    out
}
