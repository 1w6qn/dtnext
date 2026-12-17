use super::*;

const CONFUSION: &str = "variation_1";
const BLINDNESS: &str = "variation_2";
const RAGE: &str = "variation_3";
const FRENZY: &str = "variation_13";
const FUSIONS: [(u8, u8, u8); 7] = [
    (6, 9, 14),
    (1, 5, 15),
    (7, 9, 16),
    (3, 7, 17),
    (5, 6, 18),
    (2, 3, 19),
    (8, 9, 20),
];

pub(crate) fn generate_castle_zone(
    detail: &Record<'_>,
    zone: i64,
    seed: u64,
    config: Option<&RunMapConfig>,
    mode_grade: i64,
    predefined: Option<&str>,
    returning: bool,
) -> Result<Value, RuleError> {
    let (columns, tail) = match zone {
        1 => (4, SHOP),
        2 => (5, TREASURE),
        3 => (6, BATTLE_BOSS),
        4 => (6, TREASURE),
        5 => (7, BATTLE_BOSS),
        6 => (4, BATTLE_BOSS),
        _ => return Err(RuleError::bad_request(format!("古堡没有第 {zone} 层"))),
    };
    let seed = fnv1a(seed, &format!("map|zone|rogue_1|{zone}"));
    let default = FloorConfig::default();
    let rules = config
        .and_then(|config| config.floor(zone))
        .unwrap_or(&default);
    let challenge = predefined
        .and_then(|id| id.strip_prefix("rogue_1_challenge_"))
        .and_then(|id| id.parse::<u8>().ok())
        .unwrap_or(0);
    let variation = roll_variations(detail, zone, seed, mode_grade, challenge, returning);
    let enlarged = variation.iter().any(|id| id == CONFUSION);
    let frenzy = variation.iter().any(|id| id == FRENZY);
    let mut fixed = fixed_layout(challenge, zone);
    let mut heights = if let Some(types) = &fixed {
        vec![1; types.len()]
    } else if frenzy {
        let (columns, branches) = if zone <= 2 { (3, 3) } else { (4, 4) };
        zone_heights(seed, "phantom_frenzy", zone, columns, branches, &default)
    } else if zone == 1 {
        let mut rng = Rng::new(seed, "castle|entrance");
        vec![1, 2 + rng.below(2), 1 + rng.below(3), 1]
    } else {
        let mut heights = zone_heights(seed, "rogue_1", zone, columns - 1, 3, rules);
        heights.push(1);
        heights
    };
    let extra_battle = if enlarged {
        let before_tail = heights.len() - 1;
        let mut rng = Rng::new(seed, "castle|confusion");
        heights.splice(before_tail..before_tail, [1, 1 + rng.below(4)]);
        if let Some(types) = &mut fixed {
            types.splice(before_tail..before_tail, [BATTLE_NORMAL, INCIDENT]);
        } else {
            let first_variable = if zone == 1 && !frenzy { 2 } else { 0 };
            for (x, height) in heights
                .iter_mut()
                .enumerate()
                .take(before_tail)
                .skip(first_variable)
            {
                let mut rng = Rng::new(seed, &format!("castle|confusion|{x}"));
                *height = (*height + rng.below(2)).min(4);
            }
        }
        Some(before_tail)
    } else {
        None
    };
    let mut grid = Grid::new(seed, &zone.to_string(), zone, zone, heights, None);
    grid.variation = variation;
    let raging = grid.variation.iter().any(|id| id == RAGE);
    let last = grid.heights.len() - 1;
    for x in 0..=last {
        for y in 0..grid.heights[x] {
            let mut rng = Rng::new(seed, &format!("castle|node|{x}|{y}"));
            let ty = if Some(x) == extra_battle {
                BATTLE_NORMAL
            } else if let Some(types) = &fixed {
                types[x]
            } else if frenzy {
                INCIDENT
            } else if x == last {
                match (challenge, tail) {
                    (10, SHOP) => INCIDENT,
                    (12, SHOP | TREASURE) => ENTERTAINMENT,
                    _ => tail,
                }
            } else if zone == 1 && x == 0 && challenge != 7 {
                if challenge == 1 && rng.chance(0.5) {
                    BATTLE_ELITE
                } else {
                    BATTLE_NORMAL
                }
            } else if zone == 1 && x == 1 {
                if challenge == 12 {
                    ENTERTAINMENT
                } else {
                    pick_weighted(&mut rng, &[(INCIDENT, 3), (ENTERTAINMENT, 1)], rules)
                }
            } else {
                choose_node_type(zone, challenge, raging, &mut rng, rules)
            };
            grid.set_type(x, y, ty);
            if x == last {
                grid.set_zone_end(x, y);
            }
        }
    }
    assign_stages(&mut grid, detail, zone, challenge, seed);
    // 纵向锁路仅在显式配置覆盖时生成。
    grid.build_edges(false, Vertical::ChanceFrom(1, 0.0), rules);
    Ok(if frenzy {
        grid.into_zone_with_id(&format!("portal_zone_{zone}"))
    } else {
        grid.into_zone()
    })
}

fn fixed_layout(challenge: u8, zone: i64) -> Option<Vec<i64>> {
    if zone == 6 {
        return Some(vec![SHOP, REST, BATTLE_NORMAL, BATTLE_BOSS]);
    }
    match challenge {
        3 => {
            let columns = match zone {
                1 => 4,
                2 => 5,
                _ => 6,
            };
            let mut types: Vec<i64> = (0..columns)
                .map(|x| if x % 2 == 0 { SHOP } else { BATTLE_NORMAL })
                .collect();
            if matches!(zone, 3 | 5) {
                types[columns - 1] = BATTLE_BOSS;
            }
            Some(types)
        }
        11 => {
            let count = match zone {
                1 => 4,
                2 => 3,
                3 | 4 => 2,
                _ => 1,
            };
            let mut types = vec![TREASURE; count];
            types.extend([SHOP, BATTLE_BOSS]);
            Some(types)
        }
        _ => None,
    }
}

pub(super) fn node_weights(zone: i64) -> &'static [(i64, i64)] {
    if zone == 1 {
        &[
            (BATTLE_NORMAL, 60),
            (BATTLE_ELITE, 15),
            (INCIDENT, 20),
            (TREASURE, 20),
            (ENTERTAINMENT, 10),
        ]
    } else {
        &[
            (BATTLE_NORMAL, 60),
            (BATTLE_ELITE, 15),
            (INCIDENT, 20),
            (TREASURE, 20),
            (REST, 20),
            (SHOP, 10),
            (ENTERTAINMENT, 10),
        ]
    }
}

fn choose_node_type(
    zone: i64,
    challenge: u8,
    raging: bool,
    rng: &mut Rng,
    rules: &FloorConfig,
) -> i64 {
    let weights: Vec<_> = node_weights(zone)
        .iter()
        .map(|&(kind, weight)| {
            let weight = match (challenge, kind) {
                (1, BATTLE_ELITE) => weight * 4,
                (7, BATTLE_NORMAL | BATTLE_ELITE) => 0,
                (10, SHOP) => weight / 5,
                (12, ENTERTAINMENT) => weight * 4,
                (_, BATTLE_NORMAL | BATTLE_ELITE) if raging || challenge == 9 => weight * 2,
                _ => weight,
            };
            (kind, weight)
        })
        .collect();
    pick_weighted(rng, &weights, rules)
}

/// ro1_b_* 的后缀是首领序号，第Ⅲ层从前五个关卡抽取。
pub(super) fn midgame_boss_pool(detail: &Record<'_>) -> Vec<String> {
    stage_pool(detail, "ro1_b_")
        .into_iter()
        .filter(|id| {
            matches!(
                id.as_str(),
                "ro1_b_1" | "ro1_b_2" | "ro1_b_3" | "ro1_b_4" | "ro1_b_5"
            )
        })
        .collect()
}

fn assign_stages(grid: &mut Grid, detail: &Record<'_>, zone: i64, challenge: u8, seed: u64) {
    let normal = stage_pool(detail, &format!("ro1_n_{zone}_"));
    let elite = stage_pool(detail, &format!("ro1_e_{zone}_"));
    let bosses = if zone == 6 {
        vec!["ro1_b_8".into()]
    } else if zone == 5 && challenge == 11 {
        vec!["ro1_b_6".into(), "ro1_b_7".into()]
    } else if zone == 5 {
        vec!["ro1_b_6".into()]
    } else {
        midgame_boss_pool(detail)
    };
    for x in 0..grid.heights.len() {
        let mut normal = normal.clone();
        let mut elite = elite.clone();
        for y in 0..grid.heights[x] {
            let mut rng = Rng::new(seed, &format!("castle|stage|{x}|{y}"));
            let pool = match grid.types[x][y] {
                BATTLE_NORMAL => &mut normal,
                BATTLE_ELITE => &mut elite,
                BATTLE_BOSS => {
                    if let Some(stage) = pick_stage(&mut rng, &bosses) {
                        grid.set_stage(x, y, stage);
                    }
                    continue;
                }
                _ => continue,
            };
            if !pool.is_empty() {
                let stage = pool.remove(rng.below(pool.len()));
                grid.set_stage(x, y, stage);
            }
        }
    }
}

fn roll_variations(
    detail: &Record<'_>,
    zone: i64,
    seed: u64,
    grade: i64,
    challenge: u8,
    returning: bool,
) -> Vec<String> {
    let mut rng = Rng::new(seed, "castle|variations");
    let forced = match challenge {
        6 => Some(2),
        9 if zone < 6 => Some(1),
        _ => None,
    };
    let random_challenge = matches!(challenge, 9 | 11 | 12);
    // 官服没有公开抽选概率。高阶难度的双幻觉概率高于难度 2–7。
    if forced.is_none() && !random_challenge && (grade < 1 || !rng.chance(0.5)) {
        return Vec::new();
    }
    let available = record_keys(detail, "VariationData");
    let mut pool: Vec<(u8, String)> = (1..=if grade >= 8 { 13 } else { 9 })
        .filter(|number| !(zone >= 5 || returning) || *number != 13)
        .filter(|number| zone != 6 || !matches!(number, 1 | 3 | 5 | 8))
        .map(|number| (number, format!("variation_{number}")))
        .filter(|(_, id)| available.contains(id))
        .collect();
    if pool.is_empty() {
        return Vec::new();
    }
    let first = forced
        .and_then(|number| pool.iter().position(|(id, _)| *id == number))
        .unwrap_or_else(|| rng.below(pool.len()));
    let (first_number, first_id) = pool.remove(first);
    let mut ids = vec![first_id];
    if grade >= 2 && !pool.is_empty() && rng.chance(if grade >= 8 { 0.5 } else { 0.25 }) {
        let (second_number, second_id) = pool.remove(rng.below(pool.len()));
        ids.push(second_id);
        if grade >= 11 {
            let pair = (
                first_number.min(second_number),
                first_number.max(second_number),
            );
            if let Some((_, _, fusion)) = FUSIONS.into_iter().find(|&(a, b, _)| pair == (a, b)) {
                let id = format!("variation_{fusion}");
                if record_keys(detail, "FusionData").contains(&id) {
                    ids.push(id);
                }
            }
        }
    }
    ids
}

fn record_keys(detail: &Record<'_>, field: &str) -> Vec<String> {
    let Some(rows) = detail.list(field) else {
        return Vec::new();
    };
    (0..rows.len())
        .filter_map(|index| rows.table(index)?.str("Key").map(str::to_owned))
        .collect()
}

pub(crate) fn mask_castle_zone(generated: &mut Value, zone: i64) -> Option<Value> {
    let zone = generated["zones"].get_mut(zone.to_string())?;
    let blind = zone["variation"]
        .as_array()?
        .iter()
        .any(|id| id.as_str() == Some(BLINDNESS));
    if !blind {
        return None;
    }
    let nodes = zone["nodes"].as_object()?;
    let truth: Map<String, Value> = nodes
        .iter()
        .map(|(index, node)| {
            let row = match node.get("stage") {
                Some(stage) => json!({"type": node["type"], "stage": stage}),
                None => json!({"type": node["type"]}),
            };
            (index.clone(), row)
        })
        .collect();
    let truth = json!({"nodes": truth});
    refresh_castle_fog(zone, &truth, None);
    Some(truth)
}

pub(crate) fn refresh_castle_fog(
    zone: &mut Value,
    truth: &Value,
    current_pos: Option<&Value>,
) -> bool {
    let current_pos = current_pos.filter(|position| position.is_object());
    let Some(truth) = truth["nodes"].as_object() else {
        return false;
    };
    let Some(nodes) = zone["nodes"].as_object_mut() else {
        return false;
    };
    let entry = nodes
        .values()
        .filter_map(|node| node["pos"]["x"].as_i64())
        .min();
    let position_index = |position: &Value| {
        Some((position["x"].as_i64()? * 100 + position["y"].as_i64()?).to_string())
    };
    let next = current_pos
        .and_then(position_index)
        .and_then(|index| nodes.get(&index))
        .and_then(|node| node["next"].as_array())
        .map(|edges| edges.iter().filter_map(position_index).collect::<Vec<_>>())
        .unwrap_or_default();
    let mut changed = false;
    for (index, node) in nodes {
        let Some(real) = truth.get(index) else {
            continue;
        };
        let visited = node["fts"].as_i64().is_some_and(|ts| ts > 0);
        let visible = visited
            || if let Some(position) = current_pos {
                node["pos"] == *position || next.contains(index)
            } else {
                node["pos"]["x"].as_i64() == entry
            };
        let node_type = if visible {
            real["type"].as_i64().unwrap_or(UNKNOWN)
        } else {
            UNKNOWN
        };
        let visibility = i64::from(!visible);
        if node["type"].as_i64() != Some(node_type)
            || node["visibility"].as_i64() != Some(visibility)
        {
            changed = true;
        }
        node["type"] = json!(node_type);
        node["visibility"] = json!(visibility);
        if let Some(stage) = real.get("stage").filter(|_| visible) {
            changed |= node.get("stage") != Some(stage);
            node["stage"] = stage.clone();
        } else {
            changed |= node
                .as_object_mut()
                .and_then(|row| row.remove("stage"))
                .is_some();
        }
    }
    changed
}
