use super::*;

const NORMAL: &str = "BATTLE_NORMAL";
const ELITE: &str = "BATTLE_ELITE";
const BOSS: &str = "BATTLE_BOSS";
const REST: &str = "REST";
const INCIDENT: &str = "INCIDENT";
const TREASURE: &str = "TREASURE";
const ENTERTAINMENT: &str = "ENTERTAINMENT";

pub(super) fn create(
    run: &mut Run<'_>,
    mode: &str,
    uuid: &str,
    last_passed_zone: i64,
) -> Result<(), RuleError> {
    let mode_data = &run.content["modes"][mode];
    if !mode_data.is_object() {
        return Err(RuleError::bad_request("未知的灰蕈迷境难度"));
    }
    let prerequisite = mode_data["unlockMode"].as_str().unwrap_or_default();
    if !run.meta.full_unlock
        && !prerequisite.is_empty()
        && number(&run.stable["mode"][mode]["uts"]) <= 0
    {
        return Err(RuleError::bad_request("该探索难度尚未解锁"));
    }
    let full_unlock = run.meta.full_unlock;
    run.meta = RunMeta {
        rng: uuid
            .bytes()
            .fold(0_u64, |seed, byte| seed.rotate_left(5) ^ u64::from(byte)),
        full_unlock,
        counters: json!({}),
        ..RunMeta::default()
    };
    let buffs = &run.stable["outBuff"];
    run.current = empty_current();
    run.current["status"] = json!({
        "uuid": uuid, "level": 1, "exp": 0,
        "hp": 6 + number(&buffs["outbuff_hp"]).clamp(0, 2),
        "gold": 5 + number(&buffs["outbuff_gold"]).clamp(0, 5),
        "squadCapacity": 6, "populationCost": 0, "populationMax": 6,
        "cursor":{"zoneIndex":0,"position":{"x":0,"y":0},"state":FIRST_RELIC},
        "perfectWinStreak": 0, "mode": mode, "ending":"ro_ending_1",
        "showBattleCharInstId": -1, "startTime": run.now, "endTime": -1
    });
    run.current["record"] = json!({"unlockRelic":[],"unlockMode":[],"initialRelic":"","ending":""});
    let teams = (1..=8)
        .map(|i| format!("relic_b{i}"))
        .filter(|id| available(run, id))
        .map(|id| item(&id, 1))
        .collect();
    run.current["initialRewards"]["relic"] = initial_reward_options("initial_relic", teams);
    let tickets = ordinary_tickets(run);
    let mut initial: Vec<_> = run
        .choose(tickets, 3)
        .into_iter()
        .map(|id| item(&id, 1))
        .collect();
    if let Some(ticket) = initial.last_mut() {
        let id = format!("{}_sp", text(&ticket["id"]));
        *ticket = item(&id, 1);
    }
    run.current["initialRewards"]["recruit"] = initial_reward_options("initial_recruit", initial);
    if last_passed_zone >= 2 {
        let choices = run.choose(
            (1..=6).map(|i| format!("choice_startbuff_{i}")).collect(),
            3,
        );
        run.current["initialRewards"]["scene"] = scene("scene_startbuff_enter", choices);
    }
    if mode == "easy" {
        gain(run, "relic_178", 1)?;
    } else if mode == "difficult" {
        let curse = format!("relic_{}", 179 + run.sample(4));
        gain(run, &curse, 1)?;
        if let Some(id) = pick_relic(run, Some("NORMAL")) {
            gain(run, &id, 1)?;
        }
    }
    generate_floor(run, 0)
}

pub(super) fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub(super) fn item(id: &str, count: i64) -> Value {
    json!({"id":id,"count":count})
}

fn initial_reward_options(index: &str, items: Vec<Value>) -> Value {
    json!({"index":index,"items":items,"done":false})
}

fn reward(index: &str, choices: Vec<Value>) -> Value {
    let choices = choices
        .into_iter()
        .map(|entry| (text(&entry["id"]).to_owned(), entry))
        .collect::<serde_json::Map<_, _>>();
    json!({"index":index,"items":choices,"done":false})
}

fn scene(id: &str, choices: Vec<String>) -> Value {
    let choices = choices
        .into_iter()
        .map(|choice| (choice, json!(true)))
        .collect::<serde_json::Map<_, _>>();
    json!({"scene":id,"choices":choices,"done":false})
}

pub(super) fn owns(run: &Run<'_>, id: &str) -> bool {
    run.current["inventory"].as_object().is_some_and(|items| {
        items
            .values()
            .any(|v| v["id"] == id && number(&v["count"]) > 0)
    })
}

pub(super) fn available(run: &Run<'_>, id: &str) -> bool {
    run.meta.full_unlock
        || run.content["itemTable"]["items"][id]["unlockCond"].is_null()
        || number(&run.stable["relic"][id]["uts"]) > 0
}

pub(super) fn gain(run: &mut Run<'_>, id: &str, count: i64) -> Result<Value, RuleError> {
    if count <= 0 {
        return Err(RuleError::internal("灰蕈迷境奖励数量无效"));
    }
    let kind = text(&run.content["itemTable"]["items"][id]["type"]);
    match kind {
        "HP" => inc(&mut run.current["status"]["hp"], count),
        "GOLD" => inc(&mut run.current["status"]["gold"], count),
        "POPULATION" => inc(&mut run.current["status"]["populationMax"], count),
        "SQUAD_CAPACITY" => {
            let max = number(&run.content["constTable"]["squadCapacityMax"]);
            let capacity = &mut run.current["status"]["squadCapacity"];
            *capacity = json!(number(capacity).saturating_add(count).min(max));
        }
        "RELIC" | "RECRUIT_TICKET" | "UPGRADE_TICKET" => {
            if kind == "RELIC" && owns(run, id) {
                return Ok(item(id, 0));
            }
            let index = loop {
                run.meta.next_item = run
                    .meta
                    .next_item
                    .checked_add(1)
                    .ok_or_else(|| RuleError::internal("灰蕈迷境物品编号耗尽"))?;
                let id = run.meta.next_item.to_string();
                if run.current["inventory"].get(&id).is_none() {
                    break id;
                }
            };
            run.current["inventory"][&index] =
                json!({"index":index,"id":id,"count":count,"ts":run.now,"recruit":[],"upgrade":[]});
            if kind == "RELIC" {
                inc(&mut run.current["record"]["holdRelicCount"], 1);
                inc(&mut run.stable["relic"][id]["cnt"], 1);
                let buffs = run.content["itemTable"]["relics"][id]["buffs"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                for buff in buffs
                    .iter()
                    .filter(|buff| buff["key"] == "immediate_reward")
                {
                    let reward_id = text(
                        blackboard(buff, "id")
                            .get("valueStr")
                            .unwrap_or(&Value::Null),
                    );
                    let count = amount(blackboard(buff, "count"));
                    if !reward_id.is_empty() && count > 0 {
                        gain(run, reward_id, count)?;
                    } else if count < 0 {
                        let field = match reward_id {
                            "hp" => "hp",
                            "gold" => "gold",
                            "population" => "populationMax",
                            _ => "squadCapacity",
                        };
                        inc(&mut run.current["status"][field], count);
                    }
                }
                if id == "relic_b4" {
                    run.current["status"]["hp"] = json!(1);
                }
            }
        }
        _ => return Err(RuleError::internal(format!("未知的灰蕈迷境物品 {id}"))),
    }
    inc(&mut run.meta.counters["gain_resource"][id], count);
    Ok(item(id, count))
}

pub(super) fn blackboard<'a>(buff: &'a Value, key: &str) -> &'a Value {
    buff["blackboard"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["key"] == key)
        .unwrap_or(&Value::Null)
}

pub(super) fn amount(row: &Value) -> i64 {
    row["value"].as_f64().unwrap_or_default().round() as i64
}

fn value_text<'a>(buff: &'a Value, key: &str) -> &'a str {
    text(&blackboard(buff, key)["valueStr"])
}

fn factor(buff: &Value) -> f64 {
    blackboard(buff, "up")["value"].as_f64().unwrap_or_default()
}

fn effects<'r>(run: &'r Run<'_>, key: &str) -> Vec<&'r Value> {
    run.current["inventory"]
        .as_object()
        .into_iter()
        .flat_map(|items| items.values())
        .filter(|item| number(&item["count"]) > 0)
        .flat_map(|item| {
            run.content["itemTable"]["relics"][text(&item["id"])]["buffs"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .filter(|buff| buff["key"] == key)
        .collect()
}

pub(super) fn battle_earn(run: &Run<'_>, id: &str, count: i64) -> i64 {
    let increase: f64 = effects(run, "up_reward")
        .into_iter()
        .filter(|buff| {
            value_text(buff, "id") == id
                && value_text(buff, "mask")
                    .split(',')
                    .any(|mask| mask == "battle")
        })
        .map(factor)
        .sum();
    (count as f64 * (1.0 + increase)).round() as i64
}

fn reward_item(run: &Run<'_>, id: String, source: &str) -> String {
    effects(run, "change_reward")
        .into_iter()
        .find(|effect| {
            value_text(effect, "from") == id
                && value_text(effect, "mask")
                    .split(',')
                    .any(|mask| mask == source)
        })
        .map_or(id, |effect| value_text(effect, "to").to_owned())
}

fn on_enter(run: &mut Run<'_>, battle: bool) -> Result<(), RuleError> {
    let mask = if battle { "BAT" } else { "NOBAT" };
    let rewards: Vec<_> = effects(run, "node_into_reward")
        .into_iter()
        .filter(|effect| {
            value_text(effect, "node")
                .split(',')
                .any(|value| value == mask)
        })
        .map(|effect| {
            (
                value_text(effect, "id").to_owned(),
                amount(blackboard(effect, "count")),
            )
        })
        .collect();
    for (id, count) in rewards {
        if count > 0 {
            gain(run, &id, count)?;
        } else if id == "hp" {
            let hp = &mut run.current["status"]["hp"];
            let lost = (-count).min(number(hp).saturating_sub(1).max(0));
            inc(hp, -lost);
            inc(&mut run.meta.counters["cost_hp"], lost);
        }
    }
    Ok(())
}

pub(super) fn ordinary_tickets(run: &Run<'_>) -> Vec<String> {
    run.content["itemTable"]["recruitTickets"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, data)| {
            !id.ends_with("_sp")
                && data["professionList"]
                    .as_array()
                    .is_some_and(|v| v.len() == 1)
        })
        .map(|(id, _)| id.clone())
        .collect()
}

pub(super) fn pick_relic(run: &mut Run<'_>, rarity: Option<&str>) -> Option<String> {
    let pool = run.content["itemTable"]["items"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, data)| {
            data["type"] == "RELIC"
                && number(&data["value"]) > 0
                // 首开图鉴中事件、结局、行动奖励和难度专属藏品同样有估值。
                && !matches!(number(&data["sortId"]), 26 | 160..=170 | 177..=182)
                && rarity.is_none_or(|value| data["rarity"] == value)
                && available(run, id)
                && !owns(run, id)
        })
        .map(|(id, _)| id.clone())
        .collect();
    run.choose(pool, 1).pop()
}

pub(super) fn initial_reward(
    run: &mut Run<'_>,
    phase: &str,
    branch: &str,
    select: &str,
) -> Result<Value, RuleError> {
    run.require(phase)?;
    let option = run.current["initialRewards"][branch]["items"]
        .as_array()
        .and_then(|items| {
            items.iter().position(|item| {
                !select.is_empty() && item["id"] == select && number(&item["count"]) > 0
            })
        })
        .ok_or_else(|| RuleError::bad_request("开局选项不存在"))?;
    let gained = gain(run, select, 1)?;
    if phase == FIRST_RELIC {
        run.current["record"]["initialRelic"] = json!(select);
    } else {
        run.meta.counters["initial_ticket"][run.meta.next_item.to_string()] = json!(true);
        let items = &mut run.current["initialRewards"][branch]["items"];
        inc(&mut items[option]["count"], -1);
        if items
            .as_array()
            .is_some_and(|items| items.iter().any(|item| number(&item["count"]) > 0))
        {
            return Ok(json!({"items":[gained]}));
        }
    }
    run.current["initialRewards"][branch]["done"] = json!(true);
    let next = if phase == FIRST_RECRUIT {
        MOVE
    } else if run.current["initialRewards"]["scene"]["scene"].is_string() {
        FIRST_SCENE
    } else {
        FIRST_RECRUIT
    };
    run.set_phase(next);
    Ok(json!({"items":[gained]}))
}

pub(super) fn initial_scene(run: &mut Run<'_>, choice: &str) -> Result<Value, RuleError> {
    run.require(FIRST_SCENE)?;
    if run.current["initialRewards"]["scene"]["choices"][choice] != true {
        return Err(RuleError::bad_request("开局行动奖励不存在"));
    }
    let items = apply_choice(run, choice)?;
    run.current["initialRewards"]["scene"]["done"] = json!(true);
    run.set_phase(FIRST_RECRUIT);
    Ok(json!({"items":items}))
}

pub(super) fn zone(run: &Run<'_>) -> i64 {
    number(&run.current["status"]["cursor"]["zoneIndex"])
}

pub(super) fn position(run: &Run<'_>) -> Position {
    serde_json::from_value(run.current["status"]["cursor"]["position"].clone()).unwrap_or_default()
}

fn key(pos: Position) -> String {
    format!("{}", pos.x.saturating_mul(10).saturating_add(pos.y))
}

pub(super) fn node<'r>(run: &'r Run<'_>, pos: Position) -> &'r Value {
    &run.current["map"]["zones"][zone(run).to_string()]["nodes"][key(pos)]
}

pub(super) fn node_mut<'r>(run: &'r mut Run<'_>, pos: Position) -> &'r mut Value {
    let zone = zone(run).to_string();
    &mut run.current["map"]["zones"][zone]["nodes"][key(pos)]
}

fn pick_stage(run: &mut Run<'_>, floor: i64, kind: &str) -> Result<String, RuleError> {
    let pool = if kind == BOSS {
        match floor {
            2 => vec!["ro_b_1", "ro_b_2", "ro_b_3"],
            4 if owns(run, "relic_161") && !owns(run, "relic_168") => vec!["ro_b_5"],
            4 => vec!["ro_b_4"],
            5 => vec!["ro_b_6"],
            _ => vec![],
        }
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>()
    } else {
        let tag = if kind == ELITE { 'e' } else { 'n' };
        let prefix = format!("ro_{tag}_{}_", floor.min(4) + 1);
        run.content["stages"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(id, _)| id.starts_with(&prefix))
            .map(|(id, _)| id.clone())
            .collect()
    };
    run.choose(pool, 1)
        .pop()
        .ok_or_else(|| RuleError::internal("灰蕈迷境楼层缺少作战关卡"))
}

fn generate_floor(run: &mut Run<'_>, floor: i64) -> Result<(), RuleError> {
    let zone_id = format!("zone_{}", floor + 1);
    if !run.content["zones"][&zone_id].is_object() {
        return Err(RuleError::internal("灰蕈迷境楼层定义缺失"));
    }
    let depth = [5, 6, 7, 7, 8, 5][floor as usize];
    let mut nodes = serde_json::Map::new();
    for x in 0..=depth {
        let rows = if x == 0 || x == depth { 1 } else { 3 };
        for y in 0..rows {
            let pos = Position { x, y };
            let next = match x {
                _ if x == depth => vec![],
                _ if x == 0 => (0..3).map(|y| Position { x: 1, y }).collect(),
                _ if x + 1 == depth => vec![Position { x: depth, y: 0 }],
                _ => (0..3)
                    .filter(|&row| (y - row).abs() <= 1)
                    .map(|y| Position { x: x + 1, y })
                    .collect(),
            };
            let kind = if x == 0 {
                NONE
            } else if x == depth {
                match floor {
                    2 | 4 | 5 => BOSS,
                    3 => TREASURE,
                    _ => "SHOP",
                }
            } else if x == 1 && floor == 0 {
                NORMAL
            } else if floor == 5 {
                if y == 0 { REST } else { ELITE }
            } else if y == 2 {
                INCIDENT
            } else {
                [
                    NORMAL,
                    NORMAL,
                    ELITE,
                    REST,
                    INCIDENT,
                    "SHOP",
                    TREASURE,
                    ENTERTAINMENT,
                ][run.sample(8)]
            };
            let stage = if matches!(kind, NORMAL | ELITE | BOSS) {
                pick_stage(run, floor, kind)?
            } else {
                String::new()
            };
            nodes.insert(key(pos), json!({"pos":pos,"next":next,"type":kind,"fts":-1,"stageId":stage,
                "shop":{"goods":[]},"scenes":[],"battleReward":[],"earn":{"exp":0,"populationMax":0,"squadCapacity":0,"hp":0}}));
        }
    }
    run.current["map"]["zones"][floor.to_string()] = json!({"zoneId":zone_id,"nodes":nodes});
    run.current["status"]["cursor"]["zoneIndex"] = json!(floor);
    run.current["status"]["cursor"]["position"] = json!(Position::default());
    Ok(())
}

pub(super) fn move_to(run: &mut Run<'_>, to: Position) -> Result<Value, RuleError> {
    run.require(MOVE)?;
    let from = position(run);
    let reachable = node(run, from)["next"]
        .as_array()
        .is_some_and(|positions| positions.iter().any(|p| p == &json!(to)));
    let destination = node(run, to);
    if !reachable || destination["pos"] != json!(to) || number(&destination["fts"]) >= 0 {
        return Err(RuleError::bad_request("该灰蕈迷境节点不可到达"));
    }
    let kind = text(&destination["type"]).to_owned();
    run.current["status"]["cursor"]["position"] = json!(to);
    inc(&mut run.current["record"]["moveTimes"], 1);
    let battle = matches!(kind.as_str(), NORMAL | ELITE | BOSS);
    on_enter(run, battle)?;
    if battle {
        run.set_phase(BATTLE);
        return Ok(json!({}));
    }
    inc(&mut run.meta.counters["into_node_nobattle"], 1);
    if kind == "SHOP" {
        let goods = shop(run);
        node_mut(run, to)["shop"]["goods"] = json!(goods);
        run.set_phase(SHOP);
    } else {
        let scene = encounter(run, &kind)?;
        node_mut(run, to)["scenes"] = json!([scene]);
        run.set_phase(CHOICE);
    }
    Ok(json!({}))
}

pub(super) fn finish_node(run: &mut Run<'_>) -> Result<Value, RuleError> {
    let pos = position(run);
    let current = node(run, pos);
    match run.phase() {
        SHOP | REWARD => {}
        CHOICE
            if current["scenes"]
                .as_array()
                .and_then(|scenes| scenes.last())
                .is_some_and(|scene| scene["done"] == true) => {}
        _ => return Err(RuleError::bad_request("当前节点尚未完成")),
    }
    let last = current["next"].as_array().is_some_and(Vec::is_empty);
    node_mut(run, pos)["fts"] = json!(run.now);
    recruit::clear_active(run);
    if !last {
        run.set_phase(MOVE);
        return Ok(json!({}));
    }
    let floor = zone(run);
    run.current["record"]["passedZone"] = json!(floor + 1);
    run.meta.counters["floor_hp"][format!("zone_{}", floor + 1)] =
        run.current["status"]["hp"].clone();
    run.meta.counters["floor_gold"][format!("zone_{}", floor + 1)] =
        run.current["status"]["gold"].clone();
    if floor == 5 || (floor == 4 && !owns(run, "relic_168")) {
        let ending = if floor == 5 {
            "ro_ending_3"
        } else if node(run, pos)["stageId"] == "ro_b_5" {
            "ro_ending_2"
        } else {
            "ro_ending_1"
        };
        super::records::end(run, Some(ending));
    } else {
        generate_floor(run, floor + 1)?;
        run.set_phase(MOVE);
    }
    Ok(json!({}))
}

fn encounter(run: &mut Run<'_>, kind: &str) -> Result<Value, RuleError> {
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
        let chosen = if owns(run, "relic_170") && !owns(run, "relic_168") {
            26
        } else if (run.meta.full_unlock || number(&run.stable["ending"]["ro_ending_2"]["cnt"]) > 0)
            && floor <= 2
            && !owns(run, "relic_169")
        {
            25
        } else if can_route && floor <= 3 && owns(run, "relic_160") && !owns(run, "relic_161") {
            24
        } else if can_route
            && floor <= 3
            && !owns(run, "relic_160")
            && number(&counts["choice_22_1"]) > 0
            && number(&run.meta.counters["scene_count"]["scene_23_enter"]) == 0
        {
            23
        } else {
            let options: Vec<_> = (1..=28)
                .filter(|id| !matches!(id, 22..=26) || (*id == 22 && can_route && floor <= 2))
                .filter(|id| {
                    number(&run.meta.counters["scene_count"][format!("scene_{id}_enter")]) == 0
                })
                .collect();
            run.choose(options, 1).pop().unwrap_or(1)
        };
        chosen.to_string()
    };
    let enter = format!("scene_{root}_enter");
    let ids: Vec<&str> = match root.as_str() {
        "1" | "2" | "8" | "24" | "27" | "28" | "treasure" => vec!["1"],
        "3" | "4" | "6" | "7" | "9" | "10" | "11" | "14" | "15" | "17" | "18" | "19" | "20"
        | "22" | "25" | "26" => vec!["1", "2"],
        "5" | "13" => vec!["1", "2", "3"],
        "12" | "c2" => vec!["1"],
        "16" => vec!["1", "2", "3", "4", "5", "6"],
        "21" => vec!["1", "2", "3"],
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

fn apply_choice(run: &mut Run<'_>, id: &str) -> Result<Vec<Value>, RuleError> {
    let row = &run.content["choices"][id];
    if !row.is_object() {
        return Err(RuleError::bad_request("未知的灰蕈迷境事件选项"));
    }
    if id == "choice_21_1" && !owns(run, "relic_26") {
        return Err(RuleError::bad_request("缺少事件所需的收藏品"));
    }
    if let Some((field, cost)) = choice_cost(id, run) {
        let balance = number(&run.current["status"][field]);
        let retained = match field {
            "hp" => 1,
            "populationMax" => number(&run.current["status"]["populationCost"]),
            _ => 0,
        };
        if balance.saturating_sub(cost) < retained {
            return Err(RuleError::bad_request("事件所需资源不足"));
        }
        inc(&mut run.current["status"][field], -cost);
        if field == "hp" {
            inc(&mut run.meta.counters["cost_hp"], cost);
        }
    }
    inc(&mut run.meta.counters["choice_count"][id], 1);
    let choices: Vec<_> = row["param"]["rewards"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["id"].as_str().map(str::to_owned))
        .collect();
    let Some(reward) = run.choose(choices, 1).pop() else {
        return Ok(vec![]);
    };
    if run.content["stages"][&reward].is_object() {
        let pos = position(run);
        node_mut(run, pos)["stageId"] = json!(reward);
        run.set_phase(BATTLE);
        return Ok(vec![]);
    }
    let actual = if reward.starts_with("pool_recruit_") {
        let tickets = ordinary_tickets(run);
        run.choose(tickets, 1).pop()
    } else if reward.starts_with("pool_") {
        pick_relic(run, None)
    } else {
        Some(reward)
    };
    actual
        .map(|id_value| gain(run, &id_value, choice_count(id)).map(|item| vec![item]))
        .transpose()
        .map(Option::unwrap_or_default)
}

pub(super) fn select_choice(run: &mut Run<'_>, choice: &str) -> Result<Value, RuleError> {
    run.require(CHOICE)?;
    let pos = position(run);
    let current = node(run, pos)["scenes"]
        .as_array()
        .and_then(|scenes| scenes.last());
    if !current.is_some_and(|scene| scene["done"] != true && scene["choices"][choice] == true) {
        return Err(RuleError::bad_request("当前事件选项不可用"));
    }
    let items = apply_choice(run, choice)?;
    if let Some(scenes) = node_mut(run, pos)["scenes"].as_array_mut() {
        if let Some(last) = scenes.last_mut() {
            last["done"] = json!(true);
        }
    }
    let selection_count = run.meta.counters["node_choice_count"][zone(run).to_string()][key(pos)]
        [choice]
        .as_i64()
        .unwrap_or_default()
        + 1;
    let floor = zone(run).to_string();
    run.meta.counters["node_choice_count"][floor][key(pos)][choice] = json!(selection_count);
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
    Ok(json!({"items":items}))
}

fn shop(run: &mut Run<'_>) -> Vec<Value> {
    let mut items: Vec<_> = (0..4).filter_map(|_| pick_relic(run, None)).collect();
    items.sort_unstable();
    items.dedup();
    let tickets = ordinary_tickets(run);
    items.extend(run.choose(tickets, 3));
    items.extend(["hp".to_owned(), "population".to_owned()]);
    let factor = 1.0
        + effects(run, "shop_discount")
            .into_iter()
            .filter(|buff| value_text(buff, "id") == "gold")
            .map(factor)
            .sum::<f64>();
    items.iter().enumerate().map(|(i, id)| {
        let base = match id.as_str() {
            "hp" => 2,
            "population" => 3,
            _ => number(&run.content["itemTable"]["items"][id]["value"]),
        };
            let price = (base as f64 * factor.max(0.0)).ceil() as i64;
            let id = reward_item(run, id.clone(), "shop");
            json!({"index":(i + 1).to_string(),"itemId":id,"count":1,"priceId":"gold","priceCount":price})
    }).collect()
}

pub(super) fn buy(run: &mut Run<'_>, select: &[String]) -> Result<Value, RuleError> {
    run.require(SHOP)?;
    let pos = position(run);
    let mut goods = node(run, pos)["shop"]["goods"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if select.is_empty() || select.len() > goods.len() {
        return Err(RuleError::bad_request("请选择有效的商品"));
    }
    let mut selected = Vec::new();
    let mut cost = 0_i64;
    for index in select {
        let slot = goods
            .iter()
            .position(|v| v["index"] == index.as_str())
            .ok_or_else(|| RuleError::bad_request("商品不存在或已购完"))?;
        let entry = goods.remove(slot);
        cost = cost.saturating_add(number(&entry["priceCount"]));
        selected.push(entry);
    }
    if cost > number(&run.current["status"]["gold"]) {
        return Err(RuleError::bad_request("源石锭不足"));
    }
    inc(&mut run.current["status"]["gold"], -cost);
    inc(&mut run.meta.counters["shop_cost_gold"], cost);
    let mut gained = Vec::new();
    for entry in selected {
        gained.push(gain(run, text(&entry["itemId"]), number(&entry["count"]))?);
    }
    node_mut(run, pos)["shop"]["goods"] = json!(goods);
    Ok(json!({"items":gained}))
}

pub(super) fn battle_rewards(run: &mut Run<'_>, kind: &str, bonus: bool) -> Vec<Value> {
    let gold = 3
        + zone(run)
        + if kind == BOSS {
            3
        } else {
            i64::from(kind == ELITE)
        };
    let mut rewards = vec![reward(
        "1",
        vec![item("gold", battle_earn(run, "gold", gold))],
    )];
    let tickets = ordinary_tickets(run);
    let ticket = run.choose(tickets, 1).pop();
    if let Some(ticket) = ticket {
        rewards.push(reward(
            "2",
            vec![item(&reward_item(run, ticket, "battle"), 1)],
        ));
    }
    let extra = effects(run, "battle_extra_recruit")
        .into_iter()
        .map(factor)
        .fold(0.0, f64::max);
    if extra > 0.0 && run.sample(100) < (extra * 100.0).round() as usize {
        let tickets = ordinary_tickets(run);
        if let Some(ticket) = run.choose(tickets, 1).pop() {
            rewards.push(reward(
                "4",
                vec![item(&reward_item(run, ticket, "battle"), 1)],
            ));
        }
    }
    if kind == BOSS || kind == ELITE || bonus || run.sample(3) == 0 {
        let mut options: Vec<_> = pick_relic(run, None)
            .map(|id| item(&id, 1))
            .into_iter()
            .collect();
        if kind == BOSS && zone(run) == 2 && owns(run, "relic_169") {
            options.push(item("relic_170", 1));
        }
        if !options.is_empty() {
            rewards.push(reward("3", options));
        }
    }
    rewards
}

pub(super) fn select_reward(run: &mut Run<'_>, select: &Value) -> Result<Value, RuleError> {
    run.require(REWARD)?;
    let selected = select
        .as_array()
        .filter(|rows| !rows.is_empty())
        .ok_or_else(|| RuleError::bad_request("请选择有效的战斗奖励"))?;
    let pos = position(run);
    let mut rewards = node(run, pos)["battleReward"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if selected.len() > rewards.len() {
        return Err(RuleError::bad_request("战斗奖励选择重复"));
    }
    let mut items = Vec::new();
    for row in selected {
        let index = text(&row["index"]);
        let sub = text(&row["sub"]);
        let group = rewards
            .iter_mut()
            .find(|group| group["index"] == index && group["done"] == false)
            .ok_or_else(|| RuleError::bad_request("战斗奖励不存在或已领取"))?;
        let item = group["items"]
            .get(sub)
            .or_else(|| {
                group["items"]
                    .as_object()
                    .filter(|items| items.len() == 1 && sub.is_empty())
                    .and_then(|items| items.values().next())
            })
            .ok_or_else(|| RuleError::bad_request("战斗奖励选项不存在"))?;
        items.push(gain(run, text(&item["id"]), number(&item["count"]))?);
        group["done"] = json!(true);
    }
    node_mut(run, pos)["battleReward"] = json!(rewards);
    Ok(json!({"items":items}))
}
