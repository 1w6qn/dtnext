use super::*;

const THEME: &str = "rogue_4";
const NORMAL: i64 = 1;
const ELITE: i64 = 2;
const BOSS: i64 = 4;
const SHOP: i64 = 8;
const INCIDENT: i64 = 32;
const WISH: i64 = 512;
const SACRIFICE: i64 = 1024;
const STORY: i64 = 32_768;
const ALCHEMY: i64 = 131_072;
const DUEL: i64 = 262_144;

pub(super) fn id(current: &Value) -> Option<i64> {
    let game = &current["game"];
    (game["theme"].as_str() == Some(THEME) && game["mode"].as_str() == Some("CHALLENGE"))
        .then(|| {
            game["predefined"]
                .as_str()?
                .strip_prefix("rogue_4_challenge_")?
                .parse()
                .ok()
        })
        .flatten()
}

pub(super) fn initialise(current: &mut Value) {
    if id(current) == Some(4) {
        let base = current["module"]["fragment"]["limitWeight"]
            .as_i64()
            .unwrap_or(5);
        super::sarkaz::limit_bonus(current, 80 - base);
    }
}

pub(super) fn update(state: &mut PlayerState, pkg: &Package) -> Result<(), RuleError> {
    let Some(current) = state.get(&["rlv2", "current"]) else {
        return Ok(());
    };
    if id(&current).is_none() {
        return Ok(());
    }
    let brief = &current["record"]["brief"];
    let ending = (brief["success"].as_i64() == Some(1))
        .then(|| brief["ending"].as_str())
        .flatten();
    let missions = tasks(state, pkg, &current, ending)?;
    let path = ["rlv2", "current", "player", "innerMission"];
    if state.get(&path).as_ref() != Some(&missions) {
        state.set_value(&path, missions)?;
    }
    Ok(())
}

pub(super) fn tasks(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    ending: Option<&str>,
) -> Result<Value, RuleError> {
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("深入探索内容缺失"))?;
    let predefined = current["game"]["predefined"].as_str().unwrap_or_default();
    let challenge = scrap::row(&detail, "Challenges", predefined)
        .ok_or_else(|| RuleError::bad_request("深入探索条目无效"))?;
    let missions = challenge.list("ChallengeTasks").into_iter()
        .flat_map(|rows| (0..rows.len()).filter_map(move |index| rows.table(index)?.table("Value")))
        .filter_map(|task| {
            let tmpl = task.str("CompletionClass")?;
            let args = task.list("CompletionParams")?;
            let target = args.str(0)?.parse::<i64>().ok()?.max(1);
            let progress = task_value(state, pkg, current, tmpl, args.str(1).unwrap_or_default(), ending);
            Some(json!({"tmpl":tmpl,"id":task.str("TaskId")?,"progress":[progress.clamp(0,target),target]}))
        }).collect::<Vec<_>>();
    Ok(Value::Array(missions))
}

fn task_value(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    tmpl: &str,
    param: &str,
    ending: Option<&str>,
) -> i64 {
    let read = |state: &mut PlayerState, path: &[&str]| {
        crate::ext::ext_get_i64(state, &[&["rlv2", "run"][..], path].concat()).unwrap_or(0)
    };
    let enemy_kills = |state: &mut PlayerState| {
        param
            .split(',')
            .map(|id| read(state, &["enemyKills", id]))
            .sum::<i64>()
    };
    let trace = current["player"]["trace"].as_array().into_iter().flatten();
    let zones = &current["map"]["zones"];
    match tmpl {
        "CERTAIN_ZONE_ENTER" => {
            let zone_id_at = |zone: i64| zones[zone.to_string()]["id"].as_str();
            let have_visited = trace
                .filter_map(|node| node["zone"].as_i64())
                .chain(current["player"]["cursor"]["zone"].as_i64())
                .any(|zone| zone_id_at(zone) == Some(param));
            i64::from(have_visited)
        }
        "CERTAIN_ENEMY_KILL" => enemy_kills(state),
        "ENEMY_KILL_EXCLUDE" => read(state, &["killEnemy"]).saturating_sub(enemy_kills(state)),
        "NODE_ENTER" => trace
            .filter(|entry| {
                let node_type = entry["zone"]
                    .as_i64()
                    .zip(entry["position"]["x"].as_i64())
                    .zip(entry["position"]["y"].as_i64())
                    .and_then(|((zone, x), y)| {
                        zones[zone.to_string()]["nodes"][(x * 100 + y).to_string()]["type"].as_i64()
                    });
                node_type
                    .and_then(|ty| pkg.enum_name("enum__Torappu_RoguelikeEventType", ty))
                    .is_some_and(|name| param.split(',').any(|kind| kind == name))
            })
            .count() as i64,
        "ENDING_PASS" => {
            i64::from(ending.is_some_and(|active| param.split(',').any(|id| active == id)))
        }
        "ENEMY_ESCAPE" => read(state, &["sarkaz", "enemyEscape"]),
        "ITEM_GET" if param == "GOLD" => read(state, &["sarkaz", "goldGained"]),
        _ => 0,
    }
}

pub(super) fn hidden_stage_floor(current: &Value, source_floor: i64) -> i64 {
    if id(current) == Some(1) && (1..=5).contains(&source_floor) {
        if source_floor == 5 {
            2
        } else {
            5 - source_floor
        }
    } else {
        source_floor
    }
}

fn choose_stage(
    detail: &Record<'_>,
    kind: i64,
    floor: i64,
    seed: u64,
    label: &str,
) -> Option<String> {
    let prefix = match kind {
        NORMAL => format!("ro4_n_{floor}_"),
        ELITE => format!("ro4_e_{floor}_"),
        DUEL => "ro4_duel_".to_owned(),
        _ => return None,
    };
    let rows = detail.list("Stages")?;
    let mut pool = (0..rows.len())
        .filter_map(|i| rows.table(i)?.str("Key"))
        .filter(|id| id.starts_with(&prefix) && *id != "ro4_duel_b")
        .collect::<Vec<_>>();
    if pool.is_empty() && kind == ELITE {
        return choose_stage(detail, NORMAL, floor, seed, label);
    }
    pool.sort_unstable();
    if pool.is_empty() {
        return None;
    }
    let salt = format!("challenge-stage|{floor}|{label}");
    let salt_seed = seed ^ super::seed(seed as i64, THEME, &salt);
    Some(pool[rng_below(&mut SeededRng::new(salt_seed), pool.len())].to_owned())
}

fn mark_type(node: &mut Value, kind: i64) {
    if node["type"].as_i64() != Some(kind) {
        node["type"] = json!(kind);
        if let Some(node) = node.as_object_mut() {
            node.remove("stage");
            node.remove("fts");
        }
    }
}

fn battle(kind: i64) -> bool {
    matches!(kind, NORMAL | ELITE)
}

fn distribute_duels(floor: i64) -> Option<&'static [i64]> {
    Some(match floor {
        1 => &[DUEL, DUEL, DUEL, SHOP],
        2 => &[STORY, 0, DUEL, DUEL, ALCHEMY],
        3 => &[0, 0, DUEL, DUEL, ALCHEMY, BOSS],
        4 => &[0, 0, DUEL, DUEL, WISH, ALCHEMY],
        5 => &[0, DUEL, DUEL, DUEL, ALCHEMY, STORY, BOSS],
        _ => return None,
    })
}

fn rewrite_columns(columns: &mut Vec<Vec<Value>>, challenge: i64, floor: i64) -> bool {
    if challenge == 5 {
        let Some(pattern) = distribute_duels(floor) else {
            return false;
        };
        if floor == 5 && columns.len() > pattern.len() {
            columns.remove(4);
        }
        if columns.len() != pattern.len() {
            return false;
        }
        for (column, &kind) in columns.iter_mut().zip(pattern) {
            if kind > 0 {
                for node in column {
                    mark_type(node, kind);
                }
            }
        }
        return true;
    }
    if challenge != 4 || !(2..=5).contains(&floor) {
        return false;
    }
    if matches!(floor, 3 | 4) {
        if let Some(index) = columns.iter().position(|column| {
            column
                .iter()
                .all(|node| node["type"].as_i64() == Some(ALCHEMY))
        }) {
            columns.remove(index);
        }
    }
    let combat_columns = match floor {
        3 => Some(1),
        5 => Some(2),
        _ => None,
    };
    for (index, column) in columns.iter_mut().enumerate() {
        let force = combat_columns.is_some_and(|count| index < count);
        for node in column {
            let kind = node["type"].as_i64().unwrap_or(INCIDENT);
            if kind == ALCHEMY && floor == 2 {
                mark_type(node, WISH);
            } else if kind == ALCHEMY && matches!(floor, 3 | 4) {
                mark_type(node, INCIDENT);
            } else if force && !battle(kind) {
                mark_type(node, NORMAL);
            } else if combat_columns.is_some() && !force && battle(kind) {
                mark_type(node, INCIDENT);
            }
        }
    }
    true
}

pub(super) fn configure_floor(
    pkg: &Package,
    current: &Value,
    floor: i64,
    generated: &mut Value,
    seed: u64,
) {
    let Some(challenge @ (1 | 3..=6)) = id(current) else {
        return;
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return;
    };
    let Some(nodes) = generated["nodes"].as_object_mut() else {
        return;
    };
    if challenge == 1 && (1..=5).contains(&floor) {
        for (index, node) in nodes {
            let kind = node["type"].as_i64().unwrap_or(0);
            if let Some(stage) =
                choose_stage(&detail, kind, 6 - floor, seed, index).filter(|_| battle(kind))
            {
                node["stage"] = json!(stage);
            }
        }
        return;
    }

    if challenge == 3 {
        // 内容包只有倾向说明，按本局种子从允许层的不期而遇节点抽样替换。
        if floor >= 2 {
            let mut rng = SeededRng::new(seed);
            for node in nodes.values_mut() {
                if node["type"].as_i64() == Some(INCIDENT) && rng_below(&mut rng, 5) == 0 {
                    mark_type(node, SACRIFICE);
                }
            }
        }
        return;
    }

    if challenge == 6 {
        // 地图生成后替换，不改变刷新池中普通作战和紧急作战的资格。
        for node in nodes.values_mut() {
            if node["type"].as_i64().is_some_and(battle) {
                mark_type(node, INCIDENT);
            }
        }
        return;
    }

    let mut ordered = std::collections::BTreeMap::<i64, Vec<Value>>::new();
    for node in nodes.values() {
        if let Some(x) = node["pos"]["x"].as_i64() {
            ordered.entry(x).or_default().push(node.clone());
        }
    }
    let mut columns = ordered.into_values().collect::<Vec<_>>();
    for column in &mut columns {
        column.sort_by_key(|node| node["pos"]["y"].as_i64().unwrap_or_default());
    }
    if !rewrite_columns(&mut columns, challenge, floor) {
        return;
    }
    let heights = columns.iter().map(Vec::len).collect::<Vec<_>>();
    // 专属列约束已知，缺少分支宽度和出边概率。沿用通用图的列宽，按新列重新连边。
    let mut rewritten = Map::new();
    for (x, column) in columns.into_iter().enumerate() {
        for (y, mut node) in column.into_iter().enumerate() {
            let index = (x * 100 + y).to_string();
            let kind = node["type"].as_i64().unwrap_or_default();
            node["index"] = json!(index);
            node["pos"] = json!({"x":x,"y":y});
            let next_height = heights.get(x + 1).copied().unwrap_or_default();
            node["next"] = json!((0..next_height)
                .map(|y| json!({"x":x+1,"y":y}))
                .collect::<Vec<_>>());
            if next_height == 0 {
                node["zone_end"] = json!(true);
            } else if let Some(node) = node.as_object_mut() {
                node.remove("zone_end");
            }
            if node["stage"].is_null() {
                if let Some(stage) = choose_stage(&detail, kind, floor, seed, &index) {
                    node["stage"] = json!(stage);
                }
            }
            if challenge == 5 {
                node["refresh"] = json!({"usedCount":0,"count":0,"cost":1});
            }
            rewritten.insert(index, node);
        }
    }
    *nodes = rewritten;
}

pub(super) fn after_node(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    node_type: i64,
    now: i64,
) -> Result<(), RuleError> {
    let items: &[(&str, i64)] = match id(current) {
        Some(3) if node_type == SACRIFICE => &[
            ("rogue_4_population", 3),
            ("rogue_4_gold", 2),
            (super::sarkaz::IDEA, 1),
        ],
        Some(6)
            if !matches!(node_type, 0 | NORMAL | ELITE | BOSS | DUEL | 4096)
                && super::sarkaz::selected_items(current, "rogue_4_relic_legacy_176", "relic") =>
        {
            &[("rogue_4_gold", 2)]
        }
        _ => &[],
    };
    if !items.is_empty() {
        let detail = pkg
            .record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .ok_or_else(|| RuleError::internal("缺少萨卡兹主题内容"))?;
        for &(id, count) in items {
            grant_reward_item(
                state,
                pkg,
                THEME,
                &detail,
                player,
                current,
                &json!({"id":id,"count":count}),
                now,
            )?;
        }
    }
    Ok(())
}

fn attribute_rune(key: &str, entries: &[(&str, f64)]) -> Value {
    let blackboard = entries
        .iter()
        .map(|(key, value)| json!({"key":key,"value":value}))
        .collect::<Vec<_>>();
    json!({"key":key,"blackboard":blackboard})
}

fn boss_rune(key: &str, attr: &str, factor: f64) -> Value {
    json!({"key":"global_buff_normal","blackboard":[
        {"key":"key","valueStr":key},{"key":attr,"value":factor},{"key":"selector.enemy_level_type","valueStr":"BOSS"}
    ]})
}

pub(super) fn battle_runes(current: &Value, _zone: i64) -> Vec<Value> {
    match id(current) {
        Some(1) => vec![attribute_rune(
            "enemy_attribute_mul",
            &[("atk", -0.75), ("max_hp", -0.75), ("def", -0.5)],
        )],
        Some(7) => vec![attribute_rune(
            "enemy_attribute_add",
            &[("def", 2000.0), ("magic_resistance", 40.0)],
        )],
        Some(8) => vec![
            boss_rune("enemy_atk_down", "atk", 5.0),
            boss_rune("enemy_max_hp_down", "max_hp", 5.0),
        ],
        Some(11) => vec![
            attribute_rune("enemy_attribute_add", &[("magic_resistance", 30.0)]),
            attribute_rune("enemy_attribute_mul", &[("def", 2.0), ("move_speed", 0.5)]),
        ],
        _ => Vec::new(),
    }
}

pub(super) fn battle_boxes(current: &Value, pkg: &Package, stage: &str, seed: u64) -> Value {
    if id(current) != Some(12) {
        return json!({});
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return json!({});
    };
    let Some(probs) = scrap::row(&detail, "Stages", stage)
        .and_then(|row| row.list("BoxProb"))
        .filter(|list| !list.is_empty())
    else {
        return json!({});
    };
    let Some(constants) = detail.table("GameConst") else {
        return json!({});
    };
    let ids = ["NormBoxTrapId", "RareBoxTrapId", "BadBoxTrapId"];
    let choices = ids
        .iter()
        .enumerate()
        .filter(|(index, _)| probs.f32(*index).is_some_and(|weight| weight > 0.0))
        .filter_map(|(_, id)| constants.str(id))
        .collect::<Vec<_>>();
    if choices.is_empty() {
        return json!({});
    }
    let mut boxes = Map::new();
    let mut rng = SeededRng::new(seed);
    let first = rng_below(&mut rng, choices.len());
    boxes.insert(choices[first].into(), json!(1));
    if choices.len() == 1 {
        boxes.insert(choices[first].into(), json!(2));
    } else {
        let next = (first + 1 + rng_below(&mut rng, choices.len() - 1)) % choices.len();
        boxes.insert(choices[next].into(), json!(1));
    }
    Value::Object(boxes)
}

pub(super) fn upgrade_hope(current: &Value, upgrade: bool) -> i64 {
    if upgrade && id(current) == Some(2) {
        12
    } else {
        0
    }
}

pub(super) fn initial_tickets(select: &str) -> Option<[&'static str; 4]> {
    match select {
        "recruit_group_c9" => Some([
            "rogue_4_recruit_ticket_warrior",
            "rogue_4_recruit_ticket_warrior_sp",
            "rogue_4_recruit_ticket_tank",
            "rogue_4_recruit_ticket_tank_sp",
        ]),
        "recruit_group_c10" => Some([
            "rogue_4_recruit_ticket_medic",
            "rogue_4_recruit_ticket_medic_sp",
            "rogue_4_recruit_ticket_support",
            "rogue_4_recruit_ticket_support_sp",
        ]),
        _ => None,
    }
}

pub(super) fn guaranteed_temporary(current: &Value, initial: bool, ticket: &str) -> bool {
    initial
        && ticket.ends_with("_sp")
        && match id(current) {
            Some(9) => ticket.contains("_warrior_") || ticket.contains("_tank_"),
            Some(10) => ticket.contains("_support_") || ticket.contains("_medic_"),
            _ => false,
        }
}

pub(super) fn filter_tickets(current: &Value, pool: &mut Vec<String>) {
    let challenge = id(current);
    if challenge == Some(10) {
        pool.retain(|ticket| {
            !matches!(
                ticket.strip_prefix("rogue_4_recruit_ticket_"),
                Some("pioneer" | "warrior" | "tank" | "special" | "double_1" | "double_1_vip")
            )
        });
    }
    // 内容包未记录出现率倍率，保留候选并提升对应职业券的相对权重。
    let preferred = match challenge {
        Some(9) => ["warrior", "tank"],
        Some(10) => ["support", "medic"],
        _ => return,
    };
    pool.extend(
        pool.iter()
            .filter(|ticket| {
                preferred.iter().any(|class| {
                    ticket
                        .strip_prefix("rogue_4_recruit_ticket_")
                        .is_some_and(|suffix| suffix.starts_with(class))
                })
            })
            .cloned()
            .collect::<Vec<_>>(),
    );
}

pub(super) fn fragment_drop(
    current: &Value,
    pkg: &Package,
    kind: Option<i64>,
    rng: &mut SeededRng,
) -> Option<String> {
    // 内容包未记录挑战掉落权重，额外抽样只影响灵感槽。
    let favored: &[&str] = match id(current) {
        Some(2) => &["rogue_4_fragment_F_08"],
        Some(7) => &["rogue_4_fragment_F_30", "rogue_4_fragment_F_31"],
        Some(12) => &["rogue_4_fragment_F_27"],
        _ => &[],
    };
    if kind.is_none_or(|kind| kind == super::sarkaz::INSPIRATION)
        && !favored.is_empty()
        && rng_below(rng, 3) == 0
    {
        return Some(favored[rng_below(rng, favored.len())].to_owned());
    }
    super::sarkaz::random_fragment(pkg, kind, rng)
}

pub(super) fn alchemy_shield_multiplier(current: &Value) -> i64 {
    if id(current) == Some(11) {
        3
    } else {
        1
    }
}

pub(super) fn reward_bonus(pkg: &Package, current: &Value, item: &str) -> Vec<i64> {
    if id(current).is_none() {
        return Vec::new();
    }
    current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.values())
        .filter(|row| row["used"].as_bool() != Some(true))
        .filter_map(|row| row["id"].as_str())
        .filter_map(|id| relic_buffs(pkg, THEME, id))
        .flatten()
        .filter(|buff| {
            buff.key == "up_reward"
                && buff.text("id").as_deref() == Some(item)
                && buff
                    .text("mask")
                    .is_none_or(|mask| mask.split(',').any(|source| source.trim() == "battle"))
        })
        .filter_map(|buff| {
            buff.num("up")
                .filter(|value| *value > -1.0)
                .map(|value| (value * 100.0).round() as i64)
        })
        .collect()
}

pub(super) fn choose_relic(
    pkg: &Package,
    current: &Value,
    candidates: &[&str],
    rng: &mut SeededRng,
) -> usize {
    let preferred = match id(current) {
        Some(9) => &["warrior", "tank", "guard", "defender"][..],
        Some(10) => &["support", "medic", "supporter"][..],
        _ => return rng_below(rng, candidates.len()),
    };
    let mut slots = (0..candidates.len()).collect::<Vec<_>>();
    slots.extend(candidates.iter().enumerate().filter_map(|(i, relic)| {
        relic_buffs(pkg, THEME, relic)
            .is_some_and(|effects| {
                effects.iter().any(|effect| {
                    effect.text("selector.profession").is_some_and(|selector| {
                        selector.split('|').any(|name| {
                            preferred
                                .iter()
                                .any(|profession| name.eq_ignore_ascii_case(profession))
                        })
                    })
                })
            })
            .then_some(i)
    }));
    slots.get(rng_below(rng, slots.len())).copied().unwrap_or(0)
}
