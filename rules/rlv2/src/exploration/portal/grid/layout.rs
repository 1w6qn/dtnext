use super::*;

#[derive(Clone, Copy)]
struct TypeRule {
    kind: i64,
    min_distance: usize,
    max_distance: usize,
    max_count: Option<usize>,
}

// 黑潭未取得完整官方分布；使用构造快照的距离和数量范围。
const PORTAL_RULES: &[TypeRule] = &[
    TypeRule {
        kind: PORTAL,
        min_distance: 3,
        max_distance: 8,
        max_count: Some(1),
    },
    TypeRule {
        kind: DUEL,
        min_distance: 2,
        max_distance: 4,
        max_count: Some(1),
    },
    TypeRule {
        kind: BATTLE_SHOP,
        min_distance: 1,
        max_distance: usize::MAX,
        max_count: Some(2),
    },
    TypeRule {
        kind: SECRET_SHOP,
        min_distance: 2,
        max_distance: usize::MAX,
        max_count: Some(2),
    },
    TypeRule {
        kind: EMPTY_GLADE,
        min_distance: 2,
        max_distance: usize::MAX,
        max_count: Some(16),
    },
    TypeRule {
        kind: BATTLE_NORMAL,
        min_distance: 1,
        max_distance: usize::MAX,
        max_count: Some(5),
    },
    TypeRule {
        kind: BATTLE_ELITE,
        min_distance: 3,
        max_distance: usize::MAX,
        max_count: Some(5),
    },
    TypeRule {
        kind: BATTLE_BOSS,
        min_distance: 5,
        max_distance: usize::MAX,
        max_count: Some(1),
    },
    TypeRule {
        kind: RESIDENT,
        min_distance: 4,
        max_distance: usize::MAX,
        max_count: Some(1),
    },
    TypeRule {
        kind: REST,
        min_distance: 2,
        max_distance: usize::MAX,
        max_count: Some(2),
    },
    TypeRule {
        kind: INCIDENT,
        min_distance: 1,
        max_distance: usize::MAX,
        max_count: Some(4),
    },
    TypeRule {
        kind: WISH,
        min_distance: 1,
        max_distance: usize::MAX,
        max_count: Some(6),
    },
    TypeRule {
        kind: SACRIFICE,
        min_distance: 2,
        max_distance: usize::MAX,
        max_count: Some(2),
    },
    TypeRule {
        kind: EMERGENCY_AID,
        min_distance: 3,
        max_distance: 5,
        max_count: Some(1),
    },
    TypeRule {
        kind: TUNNEL,
        min_distance: 1,
        max_distance: usize::MAX,
        max_count: Some(2),
    },
    TypeRule {
        kind: RAIN_VIEW,
        min_distance: 5,
        max_distance: 8,
        max_count: Some(1),
    },
];

fn portal_choice(detail: &Record<'_>, choice: &str) -> Option<(usize, Option<usize>)> {
    let selector = choice.strip_prefix("choice_ro6_portal")?;
    let (family, suffix) = selector.rsplit_once('_')?;
    let suffix = suffix.parse::<usize>().ok()?;
    let variant = family.as_bytes().last().and_then(|ch| match ch {
        b'a'..=b'c' => Some(usize::from(*ch - b'a') + 1),
        _ => None,
    });
    let family = if variant.is_some() { &family[..family.len() - 1] } else { family };
    if family.is_empty() || !family.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let family = family.parse::<usize>().ok()?;
    if !(1..=9).contains(&family) {
        return None;
    }
    let choice_type = find_choice_type(detail, choice)?;
    match suffix {
        1..=3 if choice_type == CHOICE_SCRAP_PAY_SHOW => Some((family, variant)),
        4 if choice_type == CHOICE_TELEPORT => Some((family, variant)),
        _ => None,
    }
}

fn find_choice_type(detail: &Record<'_>, choice: &str) -> Option<i64> {
    detail.dict_record("Choices", choice)?.i64("Type")
}

pub(crate) fn resolve_target(
    detail: &Record<'_>,
    choice: &str,
) -> Option<(String, usize)> {
    let (family, variant) = portal_choice(detail, choice)?;
    let id = match variant {
        Some(n) => format!("zone_portal_normal_{family}_{n}"),
        None => format!("zone_portal_normal_{family}"),
    };
    crate::map::registered_portal(detail, &id).then_some((id, family))
}

pub(crate) fn portal_family_available(family: usize, zone: i64) -> bool {
    match family {
        7 | 8 => (1003..=1004).contains(&zone),
        9 => zone == 1002,
        _ => true,
    }
}

pub(super) fn contains_key(detail: &Record<'_>, list_name: &str, key: &str) -> bool {
    detail.records(list_name).any(|entry| entry.str("Key") == Some(key))
}

pub(super) fn random_index(rng: &mut SeededRng, len: usize) -> usize {
    ((rng.next_f64() * len as f64) as usize).min(len.saturating_sub(1))
}

pub(crate) fn require_new_portal_layout(
    state: &mut PlayerState, pkg: &Package, source_zone: i64,
) -> RuleResult {
    let floor = source_zone.checked_sub(999).filter(|floor| *floor > 0)
        .or_bad_request("黑潭入口缺少来源层")?;
    crate::map::floor_config(state, pkg, "rogue_6", floor, "树洞地图").map(|_| ())
}

pub(super) fn pick_template<'a>(pkg: &'a Package, family: usize, rng: &mut SeededRng) -> RuleResult<&'a Rogue6Construction> {
    let candidates = rogue_6_portal_templates(pkg, family as u8)?.collect::<Vec<_>>();
    candidates.get(random_index(rng, candidates.len())).copied().or_internal("黑潭构造模板缺失")
}

pub(super) fn pick_variation(detail: &Record<'_>, family: usize, rng: &mut SeededRng) -> RuleResult<String> {
    let candidates = if family <= 4 {
        (1..=4)
            .map(|index| format!("variation_{index}"))
            .collect::<Vec<_>>()
    } else {
        vec![format!("variation_{family}")]
    };
    let available = candidates
        .into_iter()
        .filter(|key| contains_key(detail, "VariationData", key))
        .collect::<Vec<_>>();
    RuleError::internal_if(available.is_empty(), "黑潭乌托邦效果数据缺失")?;
    Ok(available[random_index(rng, available.len())].clone())
}

pub(super) fn blind_spot_types(detail: &Record<'_>, zone_id: &str) -> Vec<i64> {
    detail.dict_record("RollNodeData", zone_id)
        .map(|row| {
            row.records("Groups")
                .filter_map(|group| group.table("Value")?.i64("NodeType"))
                // Native membership does not make an unsupported landing action legal.
                .filter(|kind| matches!(*kind, INCIDENT | BATTLE_NORMAL | BATTLE_ELITE | BATTLE_SHOP | WISH))
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn stage_ids(detail: &Record<'_>, return_zone: i64) -> Vec<String> {
    let mut ids = Vec::new();
    let stages = some_or!(detail.list("Stages"), return ids);
    for index in 0..stages.len() {
        if let Some(id) = stages.table(index).and_then(|entry| entry.str("Key")) {
            if matches!((id, return_zone), ("ro6_t_6", 1003..) | ("ro6_t_7", ..=1002)) {
                continue;
            }
            ids.push(id.to_string());
        }
    }
    ids
}

fn distances(template: &Rogue6Construction) -> BTreeMap<(usize, usize), usize> {
    let mut adjacent = BTreeMap::<(usize, usize), Vec<(usize, usize)>>::new();
    for &(a, b) in &template.edges {
        let (a, b) = (template_position(a), template_position(b));
        adjacent.entry(a).or_default().push(b);
        adjacent.entry(b).or_default().push(a);
    }
    let start = template_position(template.start);
    let mut result = BTreeMap::from([(start, 0)]);
    let mut pending = VecDeque::from([start]);
    while let Some(node) = pending.pop_front() {
        let next_distance = result[&node] + 1;
        for &next in adjacent.get(&node).into_iter().flatten() {
            if let std::collections::btree_map::Entry::Vacant(entry) = result.entry(next) {
                entry.insert(next_distance);
                pending.push_back(next);
            }
        }
    }
    result
}

fn pick_type(distance: usize, counts: &BTreeMap<i64, usize>, rng: &mut SeededRng) -> i64 {
    let candidates = PORTAL_RULES
        .iter()
        .filter(|rule| {
            (rule.min_distance..=rule.max_distance).contains(&distance)
                && rule
                    .max_count
                    .is_none_or(|max| counts.get(&rule.kind).copied().unwrap_or_default() < max)
        })
        .filter(|rule| rule.kind != TUNNEL)
        .collect::<Vec<_>>();
    candidates
        .get(random_index(rng, candidates.len()))
        .map(|rule| rule.kind)
        .unwrap_or(EMPTY_GLADE)
}

fn portal_stage<'a>(stages: &'a [String], kind: i64, rng: &mut SeededRng) -> Option<&'a str> {
    let pool = stages.iter().map(String::as_str).filter(|id| match kind {
        BATTLE_NORMAL => matches!(*id, "ro6_t_1" | "ro6_t_2" | "ro6_t_3" | "ro6_t_4" | "ro6_t_5"),
        BATTLE_ELITE => id.starts_with("ro6_e_t_"),
        BATTLE_BOSS => matches!(*id, "ro6_t_13" | "ro6_t_14" | "ro6_t_15"),
        RESIDENT => matches!(*id, "ro6_t_10" | "ro6_t_11"),
        DUEL => id.starts_with("ro6_duel_"),
        SHOP | BATTLE_SHOP => matches!(*id, "ro6_t_6" | "ro6_t_7"),
        _ => false,
    }).collect::<Vec<_>>();
    pool.get(random_index(rng, pool.len())).copied()
}

pub(super) fn build_zones(
    template: &Rogue6Construction,
    zone_key: i64,
    zone_id: &str,
    variation: &str,
    family: usize,
    blind_spot: &[i64],
    stages: &[String],
    rng: &mut SeededRng,
) -> (Value, Value) {
    let dist = distances(template);
    let start = template_position(template.start);
    let mut kinds = BTreeMap::from([(start, EMPTY_GLADE)]);
    let mut counts = BTreeMap::new();
    for &(slot, kind) in &template.fixed {
        kinds.insert(template_position(slot), kind);
        *counts.entry(kind).or_default() += 1;
    }
    for &slot in &template.slots {
        let slot = template_position(slot);
        if kinds.contains_key(&slot) {
            continue;
        }
        let kind = match family {
            1..=4 => if random_index(rng, 3) == 0 { BATTLE_ELITE } else { BATTLE_NORMAL },
            5 => blind_spot.get(random_index(rng, blind_spot.len())).copied().unwrap_or(EMPTY_GLADE),
            7 => BATTLE_NORMAL,
            8 => DUEL,
            9 => SACRIFICE,
            6 if random_index(rng, 3) != 0 => EMPTY_GLADE,
            _ => dist.get(&slot).map(|distance| pick_type(*distance, &counts, rng)).unwrap_or(EMPTY_GLADE),
        };
        kinds.insert(slot, kind);
        *counts.entry(kind).or_default() += 1;
    }

    let mut adjacent = BTreeMap::<(usize, usize), Vec<(usize, usize)>>::new();
    for &(a, b) in &template.edges {
        let (a, b) = (template_position(a), template_position(b));
        adjacent.entry(a).or_default().push(b);
        adjacent.entry(b).or_default().push(a);
    }
    for neighbours in adjacent.values_mut() {
        neighbours.sort_unstable();
    }

    let mut module_nodes = Map::new();
    let mut map_nodes = Map::new();
    let city_stage = (family == 7).then(|| portal_stage(stages, BATTLE_NORMAL, rng)).flatten();
    for (&(x, y), &kind) in &kinds {
        let id = format!("{}", x * 100 + y);
        let state = if (x, y) == start { 2 } else { 0 };
        let mut content = Map::new();
        if is_shop(kind) {
            content.insert("shop".into(), json!({ "goods": [] }));
        }
        module_nodes.insert(
            id.clone(),
            json!({ "content": Value::Object(content), "state": state, "show": true }),
        );

        let initial_show = (x, y) == start
            || is_map_initially_visible(kind)
            || adjacent
                .get(&start)
                .is_some_and(|nodes| nodes.contains(&(x, y)));
        let visibility = if initial_show {
            0
        } else if is_battle(kind) {
            2
        } else {
            1
        };
        let next = adjacent
            .get(&(x, y))
            .into_iter()
            .flatten()
            .map(|&(next_x, next_y)| json!({ "x": next_x, "y": next_y }))
            .collect::<Vec<_>>();
        let mut map_node = Map::new();
        map_node.insert("index".into(), json!(id));
        map_node.insert("pos".into(), json!({ "x": x, "y": y }));
        map_node.insert("next".into(), json!(next));
        map_node.insert("type".into(), json!(kind));
        map_node.insert("visibility".into(), json!(visibility));
        if let Some(stage) = city_stage.filter(|_| kind == BATTLE_NORMAL)
            .or_else(|| portal_stage(stages, kind, rng))
        {
            map_node.insert("stage".into(), json!(stage));
        }
        map_nodes.insert(id, Value::Object(map_node));
    }

    let module_zone = json!({ "nodes": Value::Object(module_nodes) });
    let map_zone = json!({
        "id": zone_id,
        "index": zone_key,
        "nodes": Value::Object(map_nodes),
        "variation": [variation],
        "type": 0,
    });
    (module_zone, map_zone)
}

pub(super) fn refresh_blind_spot(
    state: &mut PlayerState,
    detail: &Record<'_>,
    plan: &MovePlan,
    map: &mut Value,
    current: &mut Value,
    changed: &mut BTreeSet<String>,
) -> RuleResult {
    let zone = &mut map["zones"][&plan.map_key];
    if zone["variation"].get(0).and_then(Value::as_str) != Some("variation_5") {
        return Ok(());
    }
    let config_id = zone["id"].str_or_empty();
    let node_types = blind_spot_types(detail, config_id);
    if node_types.is_empty() {
        return Ok(());
    }
    let return_zone = crate::ext::ext_get_i64(state, &["rlv2", "run", "gridPortal", "returnZone"])
        .or_internal("全知者盲区缺少返回层")?;
    let stages = stage_ids(detail, return_zone);
    let step_path = ["rlv2", "run", "gridPortal", "steps"];
    let step = crate::ext::ext_get_i64(state, &step_path).unwrap_or(0).saturating_add(1);
    let mut rng = SeededRng::new(keyed(state, current, "rogue_6.blind-spot", &format!("{}|{step}", plan.zone)));
    let module = &mut current["module"];
    let nodes = zone["nodes"].as_object_mut().or_internal("黑潭网格缺失")?;
    let grid = module["gridZone"]["zones"][&plan.module_key]["nodes"]
        .as_object_mut().or_internal("黑潭节点缺失")?;
    for (id, cell) in nodes {
        let cell_state = &mut grid[id];
        let old_kind = node_kind(cell, cell_state).unwrap_or(EMPTY_GLADE);
        if cell.get("fts").is_some()
            || cell_state["state"].as_i64() != Some(0)
            || matches!(old_kind, TUNNEL | RAIN_VIEW)
        {
            continue;
        }
        let kind = node_types[random_index(&mut rng, node_types.len())];
        let stage = portal_stage(&stages, kind, &mut rng);
        if old_kind == kind && cell["stage"].as_str() == stage {
            continue;
        }
        cell["type"] = json!(kind);
        if cell["visibility"].as_i64() != Some(0) {
            cell["visibility"] = json!(if is_battle(kind) { 2 } else { 1 });
        }
        if let Some(stage) = stage {
            cell["stage"] = json!(stage);
        } else if cell.as_object_mut().and_then(|row| row.remove("stage")).is_some() {
            state.remove_value_with_delta(&["rlv2", "current", "map", "zones", &plan.map_key, "nodes", id, "stage"])?;
        }
        if is_shop(kind) {
            cell_state["content"]["shop"] = json!({"goods":[]});
        } else if cell_state["content"].as_object_mut().and_then(|row| row.remove("shop")).is_some() {
            state.remove_value_with_delta(&["rlv2", "current", "module", "gridZone", "zones",
                &plan.module_key, "nodes", id, "content", "shop"])?;
        }
        changed.insert(id.clone());
    }
    crate::ext::ext_set_i64(state, &step_path, step)?;
    Ok(())
}
