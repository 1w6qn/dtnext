use super::choices::encounter;
use super::rewards::on_enter;
use super::*;

pub(in super::super) fn zone(run: &Run<'_>) -> i64 {
    number(&run.current["status"]["cursor"]["zoneIndex"])
}

pub(in super::super) fn position(run: &Run<'_>) -> RuleResult<Position> {
    Position::deserialize(&run.current["status"]["cursor"]["position"])
        .map_err(|_| RuleError::internal("灰蕈迷境当前节点坐标无效"))
}

pub(super) fn key(pos: Position) -> String {
    format!("{}", pos.x.saturating_mul(10).saturating_add(pos.y))
}

pub(in super::super) fn node<'r>(run: &'r Run<'_>, pos: Position) -> &'r Value {
    &run.current["map"]["zones"][zone(run).to_string()]["nodes"][key(pos)]
}

pub(in super::super) fn node_mut<'r>(run: &'r mut Run<'_>, pos: Position) -> &'r mut Value {
    let zone = zone(run).to_string();
    &mut run.current["map"]["zones"][zone]["nodes"][key(pos)]
}

fn pick_stage(run: &mut Run<'_>, floor: i64, kind: &str) -> RuleResult<String> {
    let pool = if kind == BOSS {
        match floor {
            2 => vec!["ro_b_1", "ro_b_2", "ro_b_3"],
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
        run.content["stages"].object_entries()
            .filter(|(id, _)| id.starts_with(&prefix))
            .map(|(id, _)| id.clone())
            .collect()
    };
    let stage = run.choose(pool, 1).pop().or_internal("灰蕈迷境楼层缺少作战关卡")?;
    let replacement = relic_buffs(run)
        .find(|buff| buff["key"] == "change_stage" && value_text(buff, "from") == stage);
    let Some(buff) = replacement else { return Ok(stage) };
    let target = value_text(buff, "to");
    RuleError::internal_if(!run.content["stages"][target].is_object(), "灰蕈迷境收藏品替换关卡无效")?;
    Ok(target.to_owned())
}

pub(super) fn generate_floor(run: &mut Run<'_>, floor: i64) -> RuleResult {
    let zone_id = format!("zone_{}", floor + 1);
    RuleError::internal_if(!run.content["zones"][&zone_id].is_object(), "灰蕈迷境楼层定义缺失")?;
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

pub(in super::super) fn move_to(run: &mut Run<'_>, to: Position) -> RuleResult<Updated> {
    run.require(MOVE)?;
    let from = position(run)?;
    let target = json!(to);
    let reachable = node(run, from)["next"]
        .as_array()
        .is_some_and(|positions| positions.contains(&target));
    let destination = node(run, to);
    if !reachable || destination["pos"] != target || number(&destination["fts"]) >= 0 {
        return Err(RuleError::bad_request("该灰蕈迷境节点不可到达"));
    }
    let kind = text(&destination["type"]).to_owned();
    run.current["status"]["cursor"]["position"] = target;
    inc(&mut run.current["record"]["moveTimes"], 1);
    let battle = matches!(kind.as_str(), NORMAL | ELITE | BOSS);
    on_enter(run, battle)?;
    if battle {
        run.set_phase(BATTLE);
        return Ok(Updated::default());
    }
    inc(&mut run.meta.counters["into_node_nobattle"], 1);
    if kind == "SHOP" {
        let goods = shop(run);
        node_mut(run, to)["shop"]["goods"] = Value::Array(goods);
        run.set_phase(SHOP);
    } else {
        let scene = encounter(run, &kind)?;
        node_mut(run, to)["scenes"] = json!([scene]);
        run.set_phase(CHOICE);
    }
    Ok(Updated::default())
}

pub(in super::super) fn finish_node(run: &mut Run<'_>) -> RuleResult<Updated> {
    let pos = position(run)?;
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
        return Ok(Updated::default());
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
        super::super::records::end(run, Some(ending))?;
    } else {
        generate_floor(run, floor + 1)?;
        run.set_phase(MOVE);
    }
    Ok(Updated::default())
}
