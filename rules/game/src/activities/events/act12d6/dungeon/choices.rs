use super::*;

pub(super) fn encounter(run: &mut Run<'_>, kind: &str) -> RuleResult<Value> {
    let floor = zone(run);
    let root = if kind == REST {
        "rest".into()
    } else if kind == TREASURE {
        "treasure".into()
    } else if kind == ENTERTAINMENT {
        ["c1", "c2", "blackm"][run.sample(3)].into()
    } else {
        let counts = &run.meta.counters["choice_count"];
        let normal_clear = number(&run.stable["mode"]["normal"]["cnt"]) > 0;
        // 全开期可直接进入铁皮箱支线，童话三事件仍限定整装出勤与苦难之路。
        let can_route =
            (run.meta.full_unlock || normal_clear) && run.current["status"]["mode"] != "easy";
        let unseen = |id| number(&run.meta.counters["scene_count"][format!("scene_{id}_enter")]) == 0;
        let chosen = if owns(run, "relic_170") && !owns(run, "relic_168") && unseen(26) {
            26
        } else if (run.meta.full_unlock || number(&run.stable["ending"]["ro_ending_2"]["cnt"]) > 0)
            && floor <= 2
            && !owns(run, "relic_169")
            && unseen(25)
        {
            25
        } else if can_route && floor <= 3 && owns(run, "relic_160") && !owns(run, "relic_161") && unseen(24) {
            24
        } else if can_route
            && floor <= 3
            && !owns(run, "relic_160")
            && number(&counts["choice_22_1"]) > 0
            && unseen(23)
        {
            23
        } else {
            let options: Vec<_> = (1..=28)
                .filter(|id| !matches!(id, 22..=26) || (*id == 22 && can_route && floor <= 2))
                .filter(|id| unseen(*id))
                .collect();
            run.choose(options, 1).pop().unwrap_or(1)
        };
        chosen.to_string()
    };
    let enter = format!("scene_{root}_enter");
    let ids: Vec<&str> = match root.as_str() {
        "1" | "2" | "8" | "12" | "24" | "27" | "28" | "c2" | "treasure" => vec!["1"],
        "3" | "4" | "6" | "7" | "9" | "10" | "11" | "14" | "15" | "17" | "18" | "19" | "20"
        | "22" | "25" | "26" => vec!["1", "2"],
        "5" | "13" | "21" => vec!["1", "2", "3"],
        "16" => vec!["1", "2", "3", "4", "5", "6"],
        "23" => vec!["1", "5"],
        "rest" => run.choose(vec!["1", "2", "3", "4"], 3),
        "c1" => vec!["1", "7", "8"],
        "blackm" => vec!["1", "2", "3", "5"],
        _ => return Err(RuleError::internal("灰蕈迷境事件缺少入口")),
    };
    let mut choices: Vec<_> = ids
        .into_iter()
        .map(|id| format!("choice_{root}_{id}"))
        .collect();
    if matches!(root.as_str(), "12" | "c2" | "treasure" | "rest") {
        choices.push("choice_leave".into());
    }
    inc(&mut run.meta.counters["scene_count"][&enter], 1);
    Ok(scene(&enter, choices))
}

fn choice_cost(id: &str, run: &Run<'_>) -> Option<(&'static str, i64)> {
    let spend = match id {
        "choice_3_1" | "choice_21_2" | "choice_blackm_1" => ("hp", 2),
        "choice_9_1" | "choice_23_1" | "choice_23_2" | "choice_23_3" => ("hp", 1),
        "choice_20_1" | "choice_blackm_2" => ("hp", 3),
        "choice_16_4" | "choice_16_5" => ("hp", 5),
        "choice_blackm_3" => ("hp", 6),
        "choice_4_1" | "choice_5_2" | "choice_22_1" | "choice_c2_1" => ("gold", 5),
        "choice_5_1" | "choice_c1_1" => ("gold", 2),
        "choice_10_2" => ("gold", 8),
        "choice_16_1" | "choice_16_2" => ("gold", 10),
        "choice_14_1" | "choice_startbuff_4" => ("gold", number(&run.current["status"]["gold"])),
        "choice_7_1" => ("populationMax", 2),
        "choice_16_3" => ("populationMax", 4),
        "choice_startbuff_5" => ("populationMax", 1),
        id if id.starts_with("choice_12_") && id != "choice_12_6" => ("gold", 3),
        _ => return None,
    };
    Some(spend)
}

fn choice_count(id: &str) -> i64 {
    match id {
        "choice_c1_3" | "choice_1_1" | "choice_4_1" | "choice_21_2" | "choice_21_3"
        | "choice_rest_3" | "choice_startbuff_1" => 3,
        "choice_3_1" | "choice_16_1" | "choice_16_4" => 8,
        "choice_16_2" | "choice_blackm_1" => 6,
        "choice_16_3" => 10,
        "choice_16_5" => 15,
        "choice_20_2" => 4,
        "choice_21_1" => 20,
        "choice_22_2" | "choice_27_1" | "choice_rest_1" | "choice_c1_7" | "choice_startbuff_3" => 5,
        "choice_25_2" | "choice_28_1" | "choice_startbuff_2" => 2,
        _ => 1,
    }
}

pub(super) fn apply_choice(run: &mut Run<'_>, id: &str) -> RuleResult<Vec<Value>> {
    let row = &run.content["choices"][id];
    RuleError::reject_if(!row.is_object(), "未知的灰蕈迷境事件选项")?;
    RuleError::reject_if(id == "choice_21_1" && !owns(run, "relic_26"), "缺少事件所需的收藏品")?;
    if let Some((field, cost)) = choice_cost(id, run) {
        let balance = number(&run.current["status"][field]);
        let retained = match field {
            "hp" => 1,
            "populationMax" => number(&run.current["status"]["populationCost"]),
            _ => 0,
        };
        RuleError::reject_if(balance.saturating_sub(cost) < retained, "事件所需资源不足")?;
        inc(&mut run.current["status"][field], -cost);
        if field == "hp" {
            inc(&mut run.meta.counters["cost_hp"], cost);
        }
    }
    inc(&mut run.meta.counters["choice_count"][id], 1);
    let choices: Vec<_> = row["param"]["rewards"].array_items()
        .filter_map(|entry| entry["id"].as_str().map(str::to_owned))
        .collect();
    let Some(reward) = run.choose(choices, 1).pop() else {
        return Ok(vec![]);
    };
    if run.content["stages"][&reward].is_object() {
        let pos = position(run)?;
        node_mut(run, pos)["stageId"] = json!(reward);
        run.set_phase(BATTLE);
        return Ok(vec![]);
    }
    let actual = if reward.starts_with("pool_recruit_") {
        let tickets = recruit_tickets(run, &[1]);
        run.choose(tickets, 1).pop()
    } else if reward.starts_with("pool_") {
        pick_relic(run, None)
    } else {
        Some(reward)
    };
    match actual {
        Some(reward) => Ok(vec![gain(run, &reward, choice_count(id))?]),
        None => Ok(vec![]),
    }
}

pub(in super::super) fn select_choice(run: &mut Run<'_>, choice: &str) -> RuleResult<Items> {
    run.require(CHOICE)?;
    let pos = position(run)?;
    let current = node_mut(run, pos)["scenes"]
        .as_array_mut()
        .and_then(|scenes| scenes.last_mut())
        .filter(|scene| scene["done"] != true && scene["choices"][choice] == true)
        .or_bad_request("当前事件选项不可用")?;
    current["done"] = json!(true);
    let items = apply_choice(run, choice)?;
    let floor = zone(run).to_string();
    let count = &mut run.meta.counters["node_choice_count"][floor][key(pos)][choice];
    inc(count, 1);
    let selection_count = number(count);
    let max = &mut run.meta.counters["scene_choice_max"][choice];
    *max = json!(number(max).max(selection_count));
    if run.phase() != BATTLE && choice != "choice_leave" {
        let mut next = text(&run.content["choices"][choice]["nextSceneId"]).to_owned();
        let mut options = match choice {
            "choice_6_1" => vec!["choice_6_3"],
            "choice_11_1" => vec!["choice_11_3"],
            "choice_15_1" => vec!["choice_15_3"],
            "choice_17_1" => vec!["choice_17_3"],
            "choice_18_1" => vec!["choice_18_3"],
            "choice_19_1" => vec!["choice_19_3"],
            "choice_23_1" => vec!["choice_23_2", "choice_23_5"],
            "choice_23_2" => vec!["choice_23_3", "choice_23_5"],
            "choice_23_3" => vec!["choice_23_4", "choice_23_5"],
            "choice_c1_1" => {
                let n = run.sample(5);
                next = format!("scene_c1_{}", n + 2);
                vec![
                    [
                        "choice_c1_2",
                        "choice_c1_3",
                        "choice_c1_4",
                        "choice_c1_5",
                        "choice_c1_6",
                    ][n],
                ]
            }
            "choice_c1_2" | "choice_c1_3" | "choice_c1_4" | "choice_c1_5" | "choice_c1_6" => {
                vec!["choice_c1_1", "choice_leave"]
            }
            "choice_c2_1" => {
                let won = run.sample(3) == 0;
                next = if won { "scene_c2_2" } else { "scene_c2_3" }.into();
                if won {
                    vec!["choice_c2_2"]
                } else {
                    vec!["choice_c2_3", "choice_c2_4"]
                }
            }
            "choice_c2_3" => vec!["choice_c2_1", "choice_c2_4"],
            "choice_blackm_1" | "choice_blackm_2" | "choice_blackm_3" => {
                vec!["choice_blackm_4", "choice_leave"]
            }
            "choice_blackm_4" => vec![
                "choice_blackm_1",
                "choice_blackm_2",
                "choice_blackm_3",
                "choice_blackm_5",
            ],
            _ => vec!["choice_leave"],
        }
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
        if let Some(step) = choice
            .strip_prefix("choice_12_")
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|step| (1..=5).contains(step))
        {
            let won = run.sample(5) < step;
            next = if won {
                "scene_12_5".to_owned()
            } else {
                format!("scene_12_{step}")
            };
            options = vec![
                format!("choice_12_{}", if won { 6 } else { step + 1 }),
                "choice_leave".to_owned(),
            ];
        }
        if !next.is_empty() {
            inc(&mut run.meta.counters["scene_count"][&next], 1);
            if let Some(scenes) = node_mut(run, pos)["scenes"].as_array_mut() {
                scenes.push(scene(&next, options));
            }
        }
    }
    Ok(Items::new(items))
}
