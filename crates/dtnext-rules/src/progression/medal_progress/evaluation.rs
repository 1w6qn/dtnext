//! Evaluate the same package definitions against account state and derived snapshots.

mod crisis;
mod roguelike;
mod stages;

// 这类勋章需记录 0/1 进度，Derived::Flag 仅更新达成时间。
fn binary_progress(done: bool) -> super::Derived {
    super::Derived::Progress {
        progress: i64::from(done),
        target: 1,
    }
}

pub(super) mod conditions {
    use super::super::*;
    use super::{binary_progress, crisis, roguelike, stages};

    fn furniture_theme_count(state: &mut PlayerState, pkg: &Package) -> Option<i64> {
        let Some(owned) = state.object_rows(&["building", "furniture"]) else {
            return Some(0);
        };
        let index = pkg.cached_projection(|| crate::furniture::load_furniture_index(pkg));
        Some(index.as_ref().as_ref().ok()?.complete_theme_count(owned.map(|(id, _)| id.as_ref())))
    }

    fn first_gain_times(chars: &[MedalChar]) -> HashMap<String, i64> {
        let mut times = HashMap::<String, i64>::new();
        for entry in chars {
            let (Some(id), Some(ts)) = (&entry.id, entry.gain_time) else {
                continue;
            };
            times
                .entry(id.to_owned())
                .and_modify(|t| *t = (*t).min(ts))
                .or_insert(ts);
        }
        times
    }

    pub(in super::super) fn evaluate(
        pkg: &Package,
        ctx: &mut Ctx,
        state: &mut PlayerState,
        def: &MedalDef,
        param: &[String],
        now: i64,
    ) -> Option<Derived> {
        let template = def.template.as_str();
        let counter = |state: &mut PlayerState, index| {
            counter_progress(
                &ctx.baselines,
                state,
                template,
                param,
                param_num(param, index, 0),
            )
        };
        match template {
            "PassStageSome" => stages::pass_stages(pkg, ctx, state, def, param),
            "PassStoryStageSome" => stages::pass_story_stages(ctx, state, param),
            "CampaignsComplete" => {
                let camp_id = required_param(param, 0)?;
                let kills = ctx
                    .campaign_kills
                    .get_or_insert_with(|| load_campaign_kills(state));
                Some(Derived::Flag(
                    kills
                        .get(camp_id)
                        .is_some_and(|&count| count >= CAMPAIGN_FULL_KILLS),
                ))
            }
            "CharStoryUnlock" => {
                let char_id = required_param(param, 0)?;
                let story_id = required_param(param, 1)?;
                let stories = ctx
                    .char_stories
                    .get_or_insert_with(|| load_char_stories(state));
                Some(Derived::Flag(
                    stories
                        .get(char_id)
                        .is_some_and(|ids| ids.contains(story_id)),
                ))
            }
            "UnlockStoryGroup" => stages::story_group(pkg, ctx, state, def, param),
            "PassTower" => stages::passed_tower(ctx, state, param).map(binary_progress),
            "GotCharsBeforeTime" => {
                let ids: BTreeSet<_> = param
                    .first()?
                    .split(';')
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .collect();
                let deadline = param.get(1)?.trim().parse::<i64>().ok()?;
                if ids.is_empty() {
                    return None;
                }
                let first_gain = ctx.first_gain.get_or_insert_with(|| {
                    first_gain_times(ctx.chars.get_or_init(|| char_entries(state)))
                });
                let progress = ids
                    .iter()
                    .filter(|&&id| first_gain.get(id).is_some_and(|&ts| ts <= deadline))
                    .count() as i64;
                Some(Derived::Progress {
                    progress,
                    target: ids.len() as i64,
                })
            }
            "GotItemBeforeTime" => {
                // 获得时间只能证明曾经拥有，无法还原多件数量要求。
                let need = param_num(param, 0, 1);
                let item_id = param.get(1)?.as_str();
                let deadline = param.get(2)?.trim().parse::<i64>().ok()?;
                if item_id.is_empty() || need > 1 {
                    return None;
                }
                let ts = ctx
                    .item_times
                    .get_or_insert_with(|| load_item_times(state))
                    .get(item_id);
                Some(binary_progress(ts.is_some_and(|&ts| ts <= deadline)))
            }
            "CrisisStageScoreSome" => {
                crisis::reached_stage_score(ctx, state, param).map(binary_progress)
            }
            "RecruitCount"
            | "FullPotentialOverflow"
            | "BuildingWorkshopSynthesisGroupByID"
            | "BuildingManufactureProductTimes"
            | "BuildingRecycleProductCount" => counter(state, 0),
            "Rlv2KillWeather"
            | "Rlv2CopperDraw"
            | "Rlv2MoveByScrap"
            | "Rlv2TotemResonance"
            | "Rlv2GainCapsule"
            | "Rlv2SpecialZoneEnter"
            | "CrisisUseAssist"
            | "CrisisV2UseAssist"
            | "Sbv2PassRiftCount" => counter(state, 1),
            "TotalSimpleTokenCount" | "Sbv2BattleFinishWithChar" => counter(state, 2),
            "PassStageKilledTotal" => counter(state, 3),
            "PermUpgrade"
            | "UseAlchemy"
            | "Rlv2Recruit"
            | "Rlv2PassZone"
            | "Rlv2FinishBattleWithSpecChar"
                if param.first().is_some_and(|theme| theme == "rogue_4") =>
            {
                counter(state, roguelike::action_target_index(template))
            }
            "TotalCheckinCount" => {
                // showCount 仅用于兼容导入档，缺失时只计已记录的签到事件。
                let Derived::Progress { progress, target } = counter(state, 0)? else {
                    return None;
                };
                let shown = state.get_i64_or_zero(&["checkIn", "showCount"]);
                Some(Derived::Progress {
                    progress: progress.max(shown),
                    target,
                })
            }
            "BuildingGotFurnitureThemeCount" => {
                let target = positive_param(param, 0)?;
                if ctx.completed_furniture_themes.is_none() {
                    ctx.completed_furniture_themes = furniture_theme_count(state, pkg);
                }
                let progress = ctx.completed_furniture_themes?;
                Some(Derived::Progress { progress, target })
            }
            _ => evaluate_progress(pkg, ctx, state, template, param, now),
        }
    }
}

pub(super) mod progress {
    use super::super::*;
    use super::{binary_progress, crisis, roguelike};

    fn roster_progress(
        pkg: &Package,
        chars: &[MedalChar],
        template: &str,
        param: &[String],
    ) -> Option<(i64, i64)> {
        fn count(chars: &[MedalChar], matches: impl Fn(&MedalChar) -> bool) -> i64 {
            chars.iter().filter(|entry| matches(entry)).count() as i64
        }
        let raw = param.first().map_or("", String::as_str);
        let target = param_num(param, 0, 0);
        let need = param_num(param, 1, match template {
            "CharEvolveCount" | "CharEvolvePhase" => 2,
            "CharSkillSpecCount" => 3,
            "CharSkillCount" => 7,
            _ => 5,
        });
        let hits = match template {
            "CharNum" => chars.len() as i64,
            "CharEvolveCount" => count(chars, |entry| entry.phase >= need),
            "CharSkillSpecCount" => count(chars, |entry| entry.highest_spec.is_some_and(|level| level >= need)),
            "CharSkillCount" if target > 0 => count(chars, |entry| entry.skill_level >= need),
            "CharEvolvePhase" if !raw.is_empty() => {
                let hit = chars.iter().any(|entry| entry.id.as_deref() == Some(raw) && entry.phase >= need);
                return Some((i64::from(hit), 1));
            }
            "GotChars" if !raw.contains(';') => count(chars, |entry| {
                entry.id.as_deref().and_then(|id| char_rarity(pkg, id)).is_some_and(|rank| rank >= need)
            }),
            "GotChars" | "CharPotential" => {
                let ids: Vec<_> = raw.split(';').filter(|s| !s.is_empty()).collect();
                // 满潜判定直接比较 potentialRank，官服存档中 rank=4 的干员尚未计入。
                let potential = template == "CharPotential";
                if potential && ids.is_empty() {
                    return Some((count(chars, |entry| entry.potential >= need), target));
                }
                let hits = count(chars, |entry| {
                    entry.id.as_deref().is_some_and(|id| ids.contains(&id))
                        && (!potential || entry.potential >= need)
                });
                return Some((hits, ids.len() as i64));
            }
            _ => return None,
        };
        Some((hits, target))
    }

    pub(in super::super) fn evaluate_progress(
        pkg: &Package,
        ctx: &mut Ctx,
        state: &mut PlayerState,
        template: &str,
        param: &[String],
        now: i64,
    ) -> Option<Derived> {
        let (progress, target) = match template {
            template if template.starts_with("ActMultiV3") => {
                crate::multiplay_v3::missions::medal_progress(state, pkg, now, template, param)
            }
            activity::act44side::MEDAL_TEMPLATE
                if param
                    .first()
                    .is_some_and(|id| id == crate::multiplay_verify2::ID) =>
            {
                crate::multiplay_verify2::missions::medal_progress(state, pkg, now, template, param)
            }
            "ActMultiplayVerify2StageTotalScore" | "ActMultiplayVerify2PassStageWithScore" => {
                crate::multiplay_verify2::missions::medal_progress(state, pkg, now, template, param)
            }
            "PlayerLevel" => Some((
                state.get_i64_or_zero(&["status", "level"]),
                param_num(param, 0, 0),
            )),
            "JoinGameDays" => {
                let register = state
                    .get_i64(&["status", "registerTs"])
                    .filter(|&ts| ts > 0)?;
                Some((join_game_days(register, now), positive_param(param, 0)?))
            }
            "CharNum" | "GotChars" | "CharEvolveCount" | "CharPotential" | "CharSkillSpecCount"
            | "CharSkillCount" | "CharEvolvePhase" => {
                let chars = ctx.chars.get_or_init(|| char_entries(state));
                roster_progress(pkg, chars, template, param)
            }
            "GainSixStarGroupPoint" => {
                let group = required_param(param, 0)?;
                let target = positive_param(param, 1)?;
                let point = state.get_i64(&["dungeon", "sixStar", "groups", group, "point"])?;
                Some((point, target))
            }
            "Rlv2PassNode" | "Rlv2EndingCollect" | "Rlv2CollectRelic" | "Rlv2GetTeamReward"
            | "Rlv2BpLevel" => roguelike::theme_progress(pkg, ctx, state, template, param),
            "Rlv2EndingWithModeGrade"
                if matches!(
                    param.first().map(String::as_str),
                    Some("rogue_2" | "rogue_4" | "rogue_6")
                ) =>
            {
                roguelike::ending_grade(ctx, state, param)
            }
            "Rlv2PassZone"
            | "Rlv2CompleteNodeMission"
            | "Rlv2Recruit"
            | "Rlv2FinishBattleWithSpecChar"
                if param.first().is_some_and(|theme| theme == "rogue_2") =>
            {
                roguelike::rogue_2_action(state, template, param)
            }
            "Rlv2UnlockBand" if param.first().is_some_and(|theme| theme == "rogue_2") => {
                roguelike::rogue_2_bands(state, param)
            }
            name if name.starts_with("Sbv2") || name.starts_with("Sbv3") => {
                sandbox_progress(ctx, state, template, param)
            }
            "CharFavorCount" => {
                let target = positive_param(param, 0)?;
                let need = positive_param(param, 1)?;
                let curve = dtnext_rules_core::favor::FavorCurve::from_package(pkg).ok()?;
                let counts = ctx.favor.get_or_insert_with(|| {
                    let chars = ctx.chars.get_or_init(|| char_entries(state));
                    curve.percent_counts(chars.iter().map(|entry| entry.favor_points))
                });
                let hits = counts
                    .iter()
                    .filter(|(percent, _)| *percent >= need)
                    .map(|(_, count)| count)
                    .sum();
                Some((hits, target))
            }
            "MissionCompleteSome" => {
                // 任务列表允许任选，只有未指定数量时才要求完成整份列表。
                let raw = param.first().map(String::as_str).unwrap_or("");
                if raw.contains(';') {
                    let (hits, total) = ctx.editions.mission_list(raw, &ctx.claimed);
                    let target = param_num(param, 1, total);
                    Some((hits, target))
                } else {
                    Some((ctx.claimed.len() as i64, param_num(param, 0, 0)))
                }
            }
            "CrisisV2NodeSome" => crisis::node_progress(ctx, state, param),
            "CrisisV2DimScoreTotal" | "CrisisV2DimScoreSome" => {
                let total = template == "CrisisV2DimScoreTotal";
                return crisis::reached_dimension_score(ctx, state, param, total)
                    .map(binary_progress);
            }
            "CrisisTaskSome" => crisis::permanent_progress(ctx, state, param, |season, id| {
                season.tasks_done.contains(id)
            }),
            "CrisisUnlockPermRuneSome" => {
                crisis::permanent_progress(ctx, state, param, |season, id| {
                    // 合约状态最低位代表已解锁。
                    season.rune_levels.get(id).is_some_and(|mask| mask & 1 != 0)
                })
            }
            "CrisisTempClearSome" => crisis::rotation_progress(state, param),
            "CrisisStageScoreBeforeTime" => {
                return crisis::reached_score_before_time(ctx, state, param, now)
                    .map(binary_progress);
            }
            "RecalRuneStageScoreSome" => {
                let season_id = required_param(param, 0)?;
                let stage_id = required_param(param, 1)?;
                let threshold = positive_param(param, 2)?;
                let record = state.get_i64_or_zero(&[
                    "recalRune",
                    "seasons",
                    season_id,
                    "stage",
                    stage_id,
                    "record",
                ]);
                return Some(binary_progress(record >= threshold));
            }
            "CampaignsDiamondLimit" => {
                // 只有参战记录才能证明参与剿灭，getInfo 也会给新号建立上限字段。
                let target = positive_param(param, 0)?;
                let participated = state.get_i64_or_zero(&["campaignsV2", "campaignCurrentFee"])
                    > 0
                    || state
                        .object_rows(&["campaignsV2", "instances"])
                        .is_some_and(|mut instances| {
                            instances.any(|(_, entry)| {
                                entry.get_i64("maxKills").is_some_and(|kills| kills > 0)
                            })
                        });
                if !participated {
                    return None;
                }
                crate::campaign::total_fee(state, pkg).map(|fee| (fee, target))
            }
            _ => {
                return ctx
                    .editions
                    .evaluate(state, template, param, &ctx.baselines)
            }
        }?;
        Some(Derived::Progress { progress, target })
    }
}

pub(super) mod snapshot {
    use dtnext_rules_core::tables::RLV2_TABLE;
    use super::super::*;

    fn entries(state: &mut PlayerState, path: &[&str]) -> Map<String, Value> {
        match state.get(path) {
            Some(Value::Object(rows)) => rows,
            _ => Map::new(),
        }
    }

    pub(in super::super) fn load_stages(state: &mut PlayerState) -> HashMap<Arc<str>, i64> {
        state.object_rows(&["dungeon", "stages"]).into_iter().flatten()
            .map(|(id, row)| (Arc::clone(id), row.get_i64("state").unwrap_or(0))).collect()
    }

    pub(in super::super) fn load_campaign_kills(state: &mut PlayerState) -> HashMap<String, i64> {
        entries(state, &["campaignsV2", "instances"]).into_iter()
            .map(|(id, entry)| (id, entry["maxKills"].i64_or_zero())).collect()
    }

    pub(in super::super) fn load_char_stories(state: &mut PlayerState) -> HashMap<String, HashSet<Arc<str>>> {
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

    pub(in super::super) fn load_story_groups(state: &mut PlayerState) -> HashMap<String, HashSet<String>> {
        state.object_rows(&["storyreview", "groups"]).into_iter().flatten().map(|(group, row)| {
            let stories = row.get_value("stories").unwrap_or_default();
            let ids = stories.array_items().filter_map(|story| story.field_str("id").map(str::to_owned)).collect();
            (group.to_string(), ids)
        }).collect()
    }

    pub(in super::super) fn load_item_times(state: &mut PlayerState) -> HashMap<String, i64> {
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

    pub(in super::super) fn load_crisis_points(state: &mut PlayerState) -> HashMap<String, (i64, i64)> {
        entries(state, &["crisis", "season"]).into_iter().map(|(id, row)| {
            let points = |key: &str| row[key]["point"].as_i64().unwrap_or(-1);
            (id, (points("permanent"), points("temporary")))
        }).collect()
    }

    #[derive(Default)]
    pub(in super::super) struct Rlv2Theme {
        pub(in super::super) stage_sum: i64,
        pub(in super::super) ending_modes: HashSet<String>,
        pub(in super::super) ending_grade: HashMap<String, i64>,
        pub(in super::super) relics_owned: i64,
        pub(in super::super) team_rewards: i64,
        pub(in super::super) bp_point: i64,
    }

    pub(in super::super) fn load_rlv2(state: &mut PlayerState) -> HashMap<String, Rlv2Theme> {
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
                if let Some(grade) = rlv2::rogue_4_best_normal_grade(&entry) {
                    row.ending_grade.insert("NORMAL".into(), grade);
                }
            }
            if theme == "rogue_2" {
                if let Some(grade) = rlv2::rogue_2_best_normal_grade(&entry) {
                    row.ending_grade.insert("NORMAL".into(), grade);
                }
            }
            if theme == "rogue_6" {
                for mode in ["NORMAL", "MONTH_TEAM"] {
                    let endings = rlv2::rogue_6_ending_clears(state, &entry, mode);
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

    pub(in super::super) fn rlv2_bp_level(pkg: &Package, theme: &str, point: i64) -> i64 {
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
    pub(in super::super) struct CrisisV2Season {
        /// 主测试地单局各维历史最高分（`permanent.scoreSingle`）。
        pub(in super::super) score_single: Vec<i64>,
        /// 主测试地最高总分那一局的完整分数组（`permanent.scoreTotal`）。
        pub(in super::super) score_total: Vec<i64>,
        pub(in super::super) permanent_challenge: HashSet<String>,
        pub(in super::super) rune_pack: HashSet<String>,
        pub(in super::super) reward_done: HashSet<String>,
        pub(in super::super) temp_scores: HashMap<String, Vec<i64>>,
        pub(in super::super) temp_challenge: HashMap<String, HashSet<String>>,
    }

    #[derive(Default, Clone)]
    pub(in super::super) struct CrisisV1Season {
        pub(in super::super) tasks_done: HashSet<String>,
        pub(in super::super) rune_levels: HashMap<String, i64>,
    }

    fn json_dims(value: &Value) -> Vec<i64> {
        value.array_items().map(JsonValueExt::i64_or_zero).collect()
    }

    fn collect_state_keys(entries: &Value) -> HashSet<String> {
        entries.object_entries()
            .filter(|(_, row)| row.field_i64("state").or_else(|| row.as_i64()).is_some_and(|n| n >= 1))
            .map(|(id, _)| id.clone()).collect()
    }

    pub(in super::super) fn load_crisis_v2(state: &mut PlayerState) -> HashMap<String, CrisisV2Season> {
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

    pub(in super::super) fn load_crisis_v1(state: &mut PlayerState) -> HashMap<String, CrisisV1Season> {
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

    pub(in super::super) fn load_tower_best(state: &mut PlayerState) -> HashMap<String, (i64, i64)> {
        entries(state, &["tower", "outer", "towers"]).into_iter()
            .map(|(id, row)| (id, (row["best"].i64_or_zero(), row["hardBest"].i64_or_zero()))).collect()
    }

    pub(in super::super) fn load_no_mistake(state: &mut PlayerState) -> HashSet<String> {
        entries(state, &[ext::EXT, "tower", "noMistake"]).into_iter()
            .filter_map(|(id, value)| (value.as_i64() == Some(1)).then_some(id)).collect()
    }

    pub(in super::super) fn claimed_missions(state: &mut PlayerState) -> HashSet<String> {
        let mut out = HashSet::new();
        for bucket in state.object_keys(&["mission", "missions"]).unwrap_or_default() {
            let rows = state.object_rows(&["mission", "missions", &bucket]);
            out.extend(rows.into_iter().flatten()
                .filter(|(_, row)| row.get_i64("state") == Some(3))
                .map(|(id, _)| id.to_string()));
        }
        out
    }
}
