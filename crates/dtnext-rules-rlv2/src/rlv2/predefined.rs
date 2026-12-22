use dtnext_rules_core::prelude::*;
use super::*;

pub(super) struct Predefined<'a> {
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
    let rewards = row.list(field)
        .map(|list| RewardBundle::from_list(pkg, list))
        .unwrap_or_default();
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
    pub(super) fn challenge(self, brief: &Value, won: bool) -> RuleResult<Option<Value>> {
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
                    let (_, value, target) = some_or!(
                        rogue_1_opening::challenge_progress(state, &row, &current["player"]), return Ok(None)
                    );
                    json!([value, target])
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
            rogue_4_progress::sync_challenges(outer, &detail, now);
        } else if complete && !before {
            items = grant(state, pkg, theme, now, &row, "Rewards")?;
            if theme == "rogue_3" {
                outer["challenge"]["grade"][id] = json!(2);
                outer["challenge"]["reward"][id] = json!(1);
                rogue_3_modes::sync_outer(pkg, &detail, outer, true, now);
            } else {
                outer["challenge"]["reward"][id] = json!(1);
                outer["challenge"]["grade"][id] = json!(2);
            }
        }
        match theme {
            "rogue_2" => rogue_2_modes::sync_outer(pkg, outer, now),
            "rogue_5" => rogue_5_progress::sync_challenges(&detail, outer),
            _ => {}
        }
        let mut score = 0;
        let mut record = false;
        if theme == "rogue_3" {
            score = crate::ext::ext_get_i64(state, &["rlv2", "run", "samiExp"]).unwrap_or(0).max(0);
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

    pub(super) fn month_team(self, points: i64, cap: i64) -> RuleResult<Option<Value>> {
        let Self { state, pkg, current, outer, theme, now } = self;
        let id = match theme {
            "rogue_1" | "rogue_2" | "rogue_3" => some_or!(current["game"]["predefined"].as_str(), return Ok(None)),
            _ => current["game"]["predefined"].str_or_empty(),
        };
        let detail = some_or!(pkg.rogue_detail(theme), return Ok(None));
        let row = some_or!(detail.dict_record("MonthSquad", id), return Ok(None));
        let start = current["game"]["start"].as_i64().unwrap_or(now);
        let floor = || current["map"]["zones"].object_values()
            .filter_map(|zone| zone["id"].as_str()?.strip_prefix("zone_")?.parse::<i64>().ok())
            .max().unwrap_or(0);
        let practitioner = matches!(theme, "rogue_4" | "rogue_5" | "rogue_6");
        let (progress, target) = if practitioner {
            some_or!(monthly::practitioner_progress(state, pkg, &detail, &row, start, theme, id, outer), return Ok(None))
        } else if theme == "rogue_3" {
            some_or!(monthly::monthly_character(pkg, &detail, theme, id, start), return Ok(None));
            let target = match id {
                "month_team_1" => 25,
                "month_team_7" => 20,
                _ => 10,
            };
            let delta = crate::ext::ext_get_i64(state, &["rlv2", "run", "samiInterviewTask"]).unwrap_or(0);
            let previous = outer["monthTeam"]["mission"][id][0].i64_or_zero().max(0);
            let progress = if outer["monthTeam"]["reward"][id].as_i64() == Some(1) {
                previous
            } else {
                previous.saturating_add(delta).max(0)
            };
            outer["monthTeam"]["mission"][id] = json!([progress, target]);
            (progress, target)
        } else {
            let target = row.str("ZoneId").and_then(|id| id.strip_prefix("zone_")?.parse::<i64>().ok()).unwrap_or(3);
            let reached = if theme == "rogue_1" { current["player"]["cursor"]["zone"].i64_or_zero() } else { floor() };
            if let Some(chat) = row.nonempty_str("ChatId").filter(|_| reached > 0) {
                let previous = outer["collect"]["chat"][chat].i64_or_zero();
                outer["collect"]["chat"][chat] = json!(previous.max(reached));
            }
            if theme == "rogue_2" {
                rogue_2_modes::sync_outer(pkg, outer, now);
            }
            (reached, target)
        };
        let before = outer["monthTeam"]["reward"][id].as_i64() == Some(1);
        let complete = if before { practitioner } else { progress >= target };
        let mut items = Vec::new();
        let mut to = points;
        if complete && !before {
            items = grant(state, pkg, theme, now, &row, "Items")?;
            outer["monthTeam"]["reward"][id] = json!(1);
            let active = match theme {
                "rogue_1" | "rogue_3" => pkg.rogue_topic(theme).and_then(|topic| topic.i64("FullStoredTime"))
                    .is_some_and(|end| now < end) && row.i64("EndTime").is_some_and(|end| now < end),
                "rogue_2" => rogue_2_modes::awards_samples(pkg, &row, now),
                _ => monthly::update_id(pkg, &detail, theme, now).is_some()
                    && row.i64("EndTime").is_some_and(|end| now < end),
            };
            if active {
                let limit = if theme == "rogue_1" { sample_cap(pkg, theme, now).unwrap_or(i64::MAX) } else { cap };
                to = points.saturating_add(row.i64_or_zero("TokenRewardNum")).min(limit).max(points);
            }
        }
        if theme == "rogue_3" {
            if let Some(chat) = row.str("ChatId") {
                let previous = outer["collect"]["chat"][chat].i64_or_zero();
                outer["collect"]["chat"][chat] = json!(previous.max(floor()));
            }
        }
        let process = if theme == "rogue_6" { json!([progress]) } else { json!([progress, target]) };
        if practitioner {
            outer["monthTeam"]["mission"][id] = process.clone();
        }
        Ok(Some(json!({
            "bp":{"cnt":to-points,"from":points,"to":to},"gp":0,"items":items,
            "mission":{"before":before,"complete":complete,"process":process},
        })))
    }
}
