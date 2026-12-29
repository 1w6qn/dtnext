use dtnext_rules_core::prelude::*;
use crate::*;

pub(crate) struct Predefined<'a> {
    pub state: &'a mut PlayerState,
    pub pkg: &'a crate::Context<'a>,
    pub current: &'a Value,
    pub outer: &'a mut Value,
    pub theme: &'a str,
    pub now: i64,
}

fn grant(
    state: &mut PlayerState, pkg: &crate::Context<'_>, theme: &str, now: i64,
    row: &Record<'_>, field: &str,
) -> RuleResult<Vec<Value>> {
    let rewards = RewardBundle::from_list(pkg, row.list(field).or_internal("缺少预设模式奖励列表")?)?;
    let granted = (pkg.services.grant)(state, pkg, now, &rewards)?;
    if theme == "rogue_1" {
        return Ok(granted.reward_items);
    }
    Ok(rewards.into_iter().map(|item| match theme {
        "rogue_3" => json!({"id":item.id,"type":item.item_type,"count":item.count}),
        _ => json!({"id":item.id,"count":item.count,"type":item.item_type}),
    }).collect())
}

impl Predefined<'_> {
    pub(crate) fn challenge(self, brief: &Value, won: bool) -> RuleResult<Option<Value>> {
        let Self { state, pkg, current, outer, theme, now } = self;
        let id = match theme {
            "rogue_2" => some_or!(brief["predefined"].as_str(), return Ok(None)),
            "rogue_1" | "rogue_3" => some_or!(current["game"]["predefined"].as_str(), return Ok(None)),
            "rogue_4" | "rogue_5" => current["game"]["predefined"].str_or_empty(),
            _ => return Ok(None),
        };
        let detail = pkg.rogue_detail(theme);
        let (detail, row) = if theme == "rogue_4" {
            let detail = detail.or_internal("深入探索内容缺失")?;
            (detail, detail.dict_record("Challenges", id).or_bad_request("深入探索条目无效")?)
        } else {
            let detail = some_or!(detail, return Ok(None));
            (detail, some_or!(detail.dict_record("Challenges", id), return Ok(None)))
        };
        let before = if theme == "rogue_4" {
            outer["challenge"]["grade"][id].as_i64() == Some(2)
        } else {
            common::challenge_completed(outer, id)
        };
        let tasks = match theme {
            "rogue_4" => {
                let ending = if won { brief["ending"].as_str() } else { None };
                let missions = rogue_4_challenge::tasks(state, pkg, current, ending)?;
                missions.array_items().map(|mission| {
                    json!({"taskId":mission["id"],"progress":mission["progress"]})
                }).collect()
            }
            "rogue_5" => rogue_5_progress::settled_tasks(state, &row),
            "rogue_3" if !before => rogue_3_modes::challenge_tasks(state, pkg, current, &detail),
            "rogue_3" => Vec::new(),
            _ => {
                let progress = if theme == "rogue_1" {
                    let (task, value) = some_or!(
                        rogue_1_opening::challenge_progress(state, &row, &current["player"]), return Ok(None)
                    );
                    json!([value, task.target])
                } else {
                    brief["innerMissionProcess"].clone()
                };
                if before || progress.is_null() {
                    Vec::new()
                } else {
                    vec![json!({"taskId":row.str("DefaultTaskId"),"progress":progress})]
                }
            }
        };
        let repeat = matches!(theme, "rogue_4" | "rogue_5");
        let complete = (before && repeat) || (!tasks.is_empty() && tasks.iter().all(|task| {
            let value = task["progress"][0].as_i64();
            let target = task["progress"][1].as_i64();
            match theme {
                "rogue_4" | "rogue_5" => value == target,
                _ => value.zip(target).is_some_and(|(v, t)| t > 0 && v >= t),
            }
        }));
        let mut items = Vec::new();
        if theme == "rogue_4" && complete {
            outer["challenge"]["grade"][id] = json!(2);
            if outer["challenge"]["reward"][id].i64_or_zero() == 0 {
                items = grant(state, pkg, theme, now, &row, "Rewards")?;
                outer["challenge"]["reward"][id] = json!(1);
            }
            rogue_4_progress::sync_challenges(outer, &ExplorationCounts::load(state, theme), &detail, now);
        } else if complete && !before {
            items = grant(state, pkg, theme, now, &row, "Rewards")?;
            if theme == "rogue_3" {
                outer["challenge"]["grade"][id] = json!(2);
                outer["challenge"]["reward"][id] = json!(1);
                rogue_3_modes::sync_outer(state, pkg, &detail, outer, true, now);
            } else {
                outer["challenge"]["reward"][id] = json!(1);
                outer["challenge"]["grade"][id] = json!(2);
            }
        }
        match theme {
            "rogue_2" => rogue_2_modes::sync_outer(state, pkg, outer, now),
            "rogue_5" => rogue_5_progress::sync_challenges(&detail, outer)?,
            _ => {}
        }
        let mut score = 0;
        let mut record = false;
        if theme == "rogue_3" {
            score = crate::ext::ext_get_i64(state, &["rlv2", "run", "expEarned"]).unwrap_or(0).max(0);
            let best = &mut outer["challenge"]["highScore"][id];
            record = score > best.i64_or_zero();
            if record {
                *best = json!(score);
            }
        }
        let mut result = json!({"items":items,"before":before,"complete":complete,"tasks":tasks,
            "score":score,"isHighScore":record});
        if !repeat {
            result["mission"] = json!({"before":before,"complete":complete,"process":result["tasks"][0]["progress"]});
        }
        Ok(Some(result))
    }

    pub(crate) fn month_team(self, points: i64, cap: i64) -> RuleResult<Option<Value>> {
        let Self { state, pkg, current, outer, theme, now } = self;
        let id = some_or!(current["game"]["predefined"].as_str(), return Ok(None));
        let detail = some_or!(pkg.rogue_detail(theme), return Ok(None));
        let row = some_or!(detail.dict_record("MonthSquad", id), return Ok(None));
        let start = current["game"]["start"].as_i64().unwrap_or(now);
        if monthly::month_available(pkg, theme, &row, start) {
            monthly::project_chat(state, pkg, theme, &detail, &row, current, outer)?;
        }
        let before = outer["monthTeam"]["reward"][id].as_i64() == Some(1);
        let (progress, target) = if let Some(zone_id) = row.nonempty_str("ZoneId") {
            let target = zone_id.strip_prefix("zone_").and_then(|id| id.parse::<i64>().ok())
                .or_internal("月度小队目标区域无效")?;
            let reached = super::super::trace_zone_order(&current["player"]).into_iter()
                .filter_map(|index| current["map"]["zones"][index.to_string()]["id"].as_str()?
                    .strip_prefix("zone_")?.parse::<i64>().ok())
                .filter(|floor| *floor <= target)
                .max().unwrap_or(0);
            if theme == "rogue_2" {
                rogue_2_modes::sync_outer(state, pkg, outer, now);
            }
            (reached, target)
        } else {
            let task = monthly::month_objective(pkg, &detail, theme, id, start)
                .or_internal("月度小队任务配置缺失")?;
            let previous = outer["monthTeam"]["mission"][id][0].i64_or_zero();
            let progress = if before {
                previous
            } else {
                previous.saturating_add(common::run_count(state, "monthTeamProgress"))
            };
            outer["monthTeam"]["mission"][id] = json!([progress, task.goal]);
            (progress, task.goal)
        };
        let complete = if before { matches!(theme, "rogue_4" | "rogue_5" | "rogue_6") } else { progress >= target };
        let mut items = Vec::new();
        let mut to = points;
        if complete && !before {
            items = grant(state, pkg, theme, now, &row, "Items")?;
            outer["monthTeam"]["reward"][id] = json!(1);
            let active = monthly::update_id(pkg, &detail, theme, now).is_some()
                && monthly::month_available(pkg, theme, &row, now);
            if active {
                to = points.saturating_add(row.require_i64("TokenRewardNum")?).min(cap).max(points);
            }
        }
        let process = if theme == "rogue_6" { json!([progress]) } else { json!([progress, target]) };
        Ok(Some(json!({
            "bp":{"cnt":to-points,"from":points,"to":to},"gp":0,"items":items,
            "mission":{"before":before,"complete":complete,"process":process},
        })))
    }
}
