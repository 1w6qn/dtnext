use super::*;
use dtnext_rules_core::character::*;

pub(in super::super) fn start_mission(s: &mut PlayerState, d: Record<'_>, id: &str) -> RuleResult {
    let challenge = d
        .dict_record("Challenges", id)
        .or_bad_request("缺少挑战定义")?;
    let mut missions = Vec::new();
    for (id, task) in key_values(challenge.list("ChallengeTasks")) {
        let n = strings(task.list("CompletionParams"))
            .next()
            .and_then(|v| v.parse::<i64>().ok())
            .or_internal("挑战目标缺失")?;
        missions.push(json!({"id":id,"tmpl":task.str("CompletionClass"),"progress":[0,n]}));
    }
    ext_set(s, &["rlv2", "run", "innerMission"], Value::Array(missions))?;
    Ok(())
}

fn evaluate(
    p: &Package,
    task: Record<'_>,
    b: &Value,
    r: &Value,
    run: &Value,
) -> RuleResult<[i64; 2]> {
    let args: Vec<_> = strings(task.list("CompletionParams")).collect();
    let arg = |n: usize| args.get(n).copied().unwrap_or_default();
    let target = arg(0)
        .parse()
        .map_err(|_| RuleError::internal("挑战目标格式错误"))?;
    let n = |key: &str| r[key].i64_or_zero();
    let sum = |v: &Value| arg(1).split(',').map(|id| v[id].i64_or_zero()).sum::<i64>();
    let facts = &run["facts"];
    let ending = b["success"] == 1 && arg(1).split(',').any(|id| b["ending"] == id);
    let progress = match task.str("CompletionClass").unwrap_or_default() {
        "NODE_ENTER" => sum(&r["cntArrivedNodeType"]),
        "ZONE_ENTER" => n("cntZone"),
        "CERTAIN_ZONE_ENTER" => i64::from(r["zones"].array_items().any(|z| z["zoneId"] == arg(1))),
        "ITEM_COST" => {
            if arg(1) == "GOLD" {
                facts["goldSpent"].i64_or_zero()
            } else {
                facts["used"][arg(1)].i64_or_zero()
            }
        }
        "CHAR_RECRUIT" => sum(&r["cntRecruitProfession"]),
        "CHAR_RECRUIT_RARITY" => facts["recruits"]
            .object_entries()
            .filter(|(id, _)| {
                p.record(CHARACTER_TABLE, CHARS_CONTAINER, id)
                    .and_then(|v| character_rarity(&v))
                    .is_some_and(|v| arg(1).split(',').any(|x| x.parse() == Ok(v)))
            })
            .map(|(_, v)| v.i64_or_zero())
            .sum(),
        "ITEM_GET" => match arg(1) {
            "RELIC" => {
                r["relicList"].array_items().len() as i64 - run["predefinedRelics"].i64_or_zero()
            }
            "GOLD" => facts["goldGained"].i64_or_zero(),
            "POPULATION" => {
                b["endProperty"]["populationMax"].i64_or_zero()
                    - run["initialPopulation"].i64_or_zero()
            }
            "ACTIVE_TOOL" => r["activeToolList"].array_items().len() as i64,
            _ => facts["items"][arg(1)].i64_or_zero(),
        },
        "ENEMY_ESCAPE" => facts["escapes"].i64_or_zero(),
        "ENDING_PASS" => i64::from(ending),
        "ENDING_PROFESSION_PASS" => i64::from(
            ending
                && r["cntRecruitProfession"][arg(2)].i64_or_zero()
                    >= arg(3).parse().unwrap_or(i64::MAX),
        ),
        "LEVEL_REACH" => b["level"].i64_or_zero(),
        "VISION_REACH" => i64::from(
            b["endProperty"]["vision"].i64_or_zero() >= arg(1).parse().unwrap_or(i64::MAX),
        ),
        "ENEMY_KILL" => n("cntKillEnemy"),
        "TOTEM_USE" => run["record"]["totemUses"].i64_or_zero(),
        "BATTLE_STATE" => n("cntPerfectBattle"),
        "CERTAIN_ENEMY_KILL" => sum(&facts["kills"]),
        "ENEMY_KILL_EXCLUDE" => n("cntKillEnemy") - sum(&facts["kills"]),
        "SPZONE_NODE_UNLOCK" => facts["spZoneSteps"].i64_or_zero(),
        _ => return Err(RuleError::internal("未知挑战任务类型")),
    };
    Ok([progress.max(0), target])
}
pub(super) fn finish_mission(
    s: &mut PlayerState,
    p: &Package,
    b: &mut Value,
    r: &Value,
    run: &Value,
) -> RuleResult {
    let t = b["theme"].str_or_empty().to_owned();
    let d = outer::detail(p, &t)?;
    let id = b["predefined"].str_or_empty().to_owned();
    if b["mode"] == "CHALLENGE" {
        let challenge = d
            .dict_record("Challenges", &id)
            .or_internal("缺少挑战定义")?;
        let mut done = true;
        for (i, (_, task)) in key_values(challenge.list("ChallengeTasks")).enumerate() {
            let [value, target] = evaluate(p, task, b, r, run)?;
            b[if i == 0 {
                "innerMissionProcess"
            } else {
                "innerMissionProcessAddition"
            }] = json!([value, target]);
            done &= value >= target;
        }
        b["innerMission"] = json!(done);
    } else if b["mode"] == "MONTH_TEAM" {
        let team = d
            .dict_record("MonthSquad", &id)
            .or_internal("缺少月度预设")?;
        let (value, target) = if let Some(zone) = team.nonempty_str("ZoneId") {
            (
                i64::from(r["zones"].array_items().any(|v| v["zoneId"] == zone)),
                1,
            )
        } else {
            let desc = team
                .nonempty_str("TaskDes")
                .or_internal("月度预设缺少目标")?;
            let target = desc
                .split(|v: char| !v.is_ascii_digit())
                .find_map(|v| v.parse::<i64>().ok())
                .or_internal("月度任务目标无效")?;
            let before = s
                .get(&["rlv2", "outer", &t, "monthTeam", "mission", &id])
                .unwrap_or_default();
            let value = run["facts"]["monthTeam"].i64_or_zero();
            (before[0].i64_or_zero() + value, target)
        };
        b["innerMissionProcess"] = json!([value, target]);
        b["innerMission"] = json!(value >= target);
    }
    Ok(())
}
pub(super) fn settle(s: &mut PlayerState, c: &Context<'_>, now: i64, b: &Value) -> RuleResult<i64> {
    let t = b["theme"].str_or_empty();
    let id = b["predefined"].str_or_empty();
    let d = outer::detail(c, t)?;
    let mut samples = 0;
    let (kind, row, list) = match b["mode"].str_or_empty() {
        "CHALLENGE" => {
            if b["innerMission"] != true {
                return Ok(0);
            }
            let task = d
                .dict_record("Challenges", id)
                .or_internal("找不到本次挑战")?;
            s.set_i64(&["rlv2", "outer", t, "challenge", "grade", id], 2)?;
            let name = task.nonempty_str("ChallengeName");
            let group = task.nonempty_str("ChallengeGroupName");
            for (key, next) in key_values(d.list("Challenges")) {
                let Some(cond) = next.nonempty_str("ChallengeUnlockDesc") else {
                    continue;
                };
                let path = ["rlv2", "outer", t, "challenge", "grade", key];
                if s.get_i64_or_zero(&path) == 0
                    && [name, group]
                        .into_iter()
                        .flatten()
                        .any(|v| cond.contains(&format!("<{v}>")))
                {
                    s.set_i64(&path, 1)?;
                }
            }
            ("challenge", task, "Rewards")
        }
        "MONTH_TEAM" => {
            let team = d
                .dict_record("MonthSquad", id)
                .or_internal("找不到月度小队")?;
            let archive = d.table("ArchiveComp").and_then(|v| v.table("Chat"));
            if let Some(chat) = team.nonempty_str("ChatId") {
                if let Some(row) = archive.and_then(|v| v.dict_record("Chat", chat)) {
                    let zones = ext_get(s, &["rlv2", "run", "record", "zones"]).unwrap_or_default();
                    let path = ["rlv2", "outer", t, "collect", "chatV2", chat];
                    let mut history = s.get(&path).unwrap_or_else(|| json!([]));
                    for item in row.records("ChatItemList") {
                        let Some(zone) = item.str("ChatZoneId") else {
                            continue;
                        };
                        if zones.array_items().any(|z| z["zoneId"] == zone)
                            && !history.array_items().any(|v| v == zone)
                        {
                            history
                                .as_array_mut()
                                .or_internal("小队对话记录格式无效")?
                                .push(json!(zone));
                        }
                    }
                    s.set_value(&path, history)?;
                }
            }
            s.set_value(
                &["rlv2", "outer", t, "monthTeam", "mission", id],
                &b["innerMissionProcess"],
            )?;
            if b["innerMission"] != true {
                return Ok(0);
            }
            if team.i64_or_zero("StartTime") <= now && team.i64_or_zero("EndTime") > now {
                samples = team.i64_or_zero("TokenRewardNum")
            }
            ("monthTeam", team, "Items")
        }
        _ => return Ok(0),
    };
    let path = ["rlv2", "outer", t, kind, "reward", id];
    if s.get_i64_or_zero(&path) > 0 {
        return Ok(0);
    }
    let rewards: Vec<_> = row
        .records(list)
        .map(|v| RewardBundle::from_record(c, v))
        .collect();
    (c.services.grant)(s, c, now, &rewards)?;
    s.set_i64(&path, 1)?;
    Ok(samples)
}
