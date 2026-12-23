use dtnext_rules_core::prelude::*;
use super::super::rogue_4_mechanics::{self, THEME};
use super::super::*;

const PERMANENT_LEVELS: usize = 5;

const TYPES: [(&str, i64); 3] = [
    ("REST", EV_REST),
    ("BATTLE_SHOP", EV_BATTLE_SHOP),
    ("ALCHEMY", rogue_4_mechanics::EV_ALCHEMY),
];

fn types(pkg: &Package) -> Option<dtnext_data::List<'_>> {
    pkg.rogue_module(THEME)?
        .table("NodeUpgrade")?
        .list("NodeUpgradeDataMap")
}

pub fn seed_template_rogue_4_node_upgrades(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> RuleResult {
    const OUTER: &[&str] = &["rlv2", "outer", THEME, "collect"];
    const UPGRADES: &[&str] = &["rlv2", "outer", THEME, "collect", "nodeUpgrade"];
    if !common::topic_open(state, pkg, THEME, now)
        || !state.get(OUTER).is_some_and(|row| row.is_object())
        || common::current_theme(state).is_some()
    {
        return Ok(());
    }
    let Some(rows) = types(pkg) else { return Ok(()) };
    let mut seeded = state.get(UPGRADES).unwrap_or_else(|| json!({}));
    RuleError::internal_if(!seeded.is_object(), "Invalid Sarkaz impression collection")?;
    for (ty, _) in TYPES {
        let invalid = || RuleError::internal(format!("Invalid Sarkaz permanent node upgrades: {ty}"));
        let row = rogue_4_mechanics::dict_entry(rows, ty).ok_or_else(invalid)?;
        let list = row.list("PermItemList").ok_or_else(invalid)?;
        let mut by_level = [None; PERMANENT_LEVELS];
        for item in list.records() {
            let index = item.i64("NodeLevel").and_then(|level| usize::try_from(level).ok())
                .and_then(|level| level.checked_sub(1))
                .filter(|&level| level < PERMANENT_LEVELS).ok_or_else(invalid)?;
            let id = item.str("UpgradeId").filter(|id| id.starts_with("node_update_"))
                .ok_or_else(invalid)?;
            if by_level.contains(&Some(id)) || by_level[index].replace(id).is_some() {
                return Err(invalid());
            }
        }
        let ids = by_level.into_iter().collect::<Option<Vec<_>>>().ok_or_else(invalid)?;
        seeded[ty] = json!({"unlockList":ids});
    }
    if state.get(UPGRADES) != Some(seeded.clone()) {
        state.set_value(UPGRADES, seeded)?;
    }
    Ok(())
}

fn permanent(upgrades: &Value, ty: &str) -> Vec<Value> {
    upgrades[ty]["unlockList"].array_items()
        .filter(|id| id.as_str().is_some_and(|id| id.starts_with("node_update_")))
        .cloned()
        .collect()
}

fn roll_temp<'a>(row: Record<'a>, now: i64, ty: &str) -> Option<&'a str> {
    let rows = row.list("TempItemList")?;
    if rows.len() == 0 {
        return None;
    }
    let mut rng = SeededRng::new(seed(now, THEME, ty));
    rows.table(rng_below(&mut rng, rows.len()))?
        .str("UpgradeId")
}

pub(in crate::rlv2) fn initialise(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    now: i64,
) -> RuleResult {
    let rows = some_or!(types(pkg), return Ok(()));
    let mut outer = state
        .get(&["rlv2", "outer", THEME, "collect", "nodeUpgrade"])
        .unwrap_or_else(|| json!({}));
    let mut info = Map::new();
    for (ty, _) in TYPES {
        let row = some_or!(rogue_4_mechanics::dict_entry(rows, ty), continue);
        let upgrades = permanent(&outer, ty);
        let index = upgrades.len() as i64 - 1;
        let temp = if upgrades.len() == PERMANENT_LEVELS {
            roll_temp(row, now, ty).unwrap_or_default()
        } else {
            ""
        };
        outer[ty] = json!({"unlockList": upgrades});
        info.insert(
            ty.to_string(),
            json!({"upgradeList": upgrades, "currUpgradeIndex": index, "tempUpgrade": temp}),
        );
    }
    state.set_value(&["rlv2", "outer", THEME, "collect", "nodeUpgrade"], outer)?;
    current["module"]["nodeUpgrade"] = json!({"nodeTypeInfoMap": info});
    Ok(())
}

fn info<'a>(current: &'a Value, ty: &str) -> &'a Value {
    &current["module"]["nodeUpgrade"]["nodeTypeInfoMap"][ty]
}

pub(in crate::rlv2) fn unlocked(current: &Value, ty: &str, id: &str) -> bool {
    info(current, ty)["upgradeList"]
        .as_array()
        .is_some_and(|upgrades| upgrades.iter().any(|upgrade| upgrade.as_str() == Some(id)))
}

fn deepened<'a>(current: &'a Value, ty: &str) -> Option<&'a str> {
    let id = info(current, ty)["tempUpgrade"]
        .as_str()
        .filter(|id| !id.is_empty())?;
    unlocked(current, ty, id).then_some(id)
}

fn next_node_has_type(current: &Value, ty: &str) -> bool {
    let (_, wanted) = some_or!(TYPES.into_iter().find(|(name, _)| *name == ty), return false);
    let cursor = &current["player"]["cursor"];
    let zone = cursor["zone"].i64_or_zero().to_string();
    let nodes = some_or!(current["map"]["zones"][&zone]["nodes"].as_object(), return false);
    let origin = nodes
        .values()
        .find(|node| node["pos"] == cursor["position"]);
    let first = nodes
        .values()
        .filter_map(|node| node["pos"]["x"].as_i64())
        .min();
    nodes.values().any(|node| {
        if node["fts"].as_i64().is_some() || node["type"].as_i64() != Some(wanted) {
            return false;
        }
        match origin {
            None => node["pos"]["x"].as_i64() == first,
            Some(origin) => origin["next"].as_array().is_some_and(|next| {
                next.iter()
                    .any(|edge| edge["x"] == node["pos"]["x"] && edge["y"] == node["pos"]["y"])
            }),
        }
    })
}

pub fn upgrade_node(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    ty: &str,
) -> RuleResult<Vec<Value>> {
    let mut current = rogue_4_mechanics::current(state)?;
    if current["game"]["mode"].as_str() != Some("NORMAL")
        || current["player"]["state"].as_str() != Some("WAIT_MOVE")
        || !next_node_has_type(&current, ty)
    {
        return Err(RuleError::bad_request("当前没有可重建的印象节点"));
    }
    let row = types(pkg)
        .and_then(|rows| rogue_4_mechanics::dict_entry(rows, ty)).or_bad_request("未知印象重建节点")?;
    let mut outer = state
        .get(&["rlv2", "outer", THEME, "collect", "nodeUpgrade"])
        .unwrap_or_else(|| json!({}));
    let mut unlocks = permanent(&outer, ty);
    let snapshot = info(&current, ty);
    let mut active = snapshot["upgradeList"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| unlocks.clone());
    let is_permanent = unlocks.len() < PERMANENT_LEVELS;
    let temp = snapshot["tempUpgrade"]
        .as_str()
        .filter(|id| !id.is_empty())
        .or_else(|| roll_temp(row, current["game"]["start"].as_i64().unwrap_or(now), ty))
        .map(str::to_owned);
    let list = row
        .list(if is_permanent {
            "PermItemList"
        } else {
            "TempItemList"
        }).or_bad_request("缺少印象重建配置")?;
    let option = list.records()
        .find(|entry| {
            if is_permanent {
                entry.i64("NodeLevel") == Some(unlocks.len() as i64 + 1)
            } else {
                entry.str("UpgradeId") == temp.as_deref()
            }
        }).or_bad_request("没有可用的印象重建配置")?;
    let id = option.str("UpgradeId").or_bad_request("未知印象重建效果")?;
    RuleError::reject_if(active.iter().any(|value| value.as_str() == Some(id)), "本次探索已完成该节点印象加深")?;
    rogue_4_mechanics::consume_item(
        &mut current,
        option.str("CostItemId").unwrap_or(rogue_4_mechanics::IDEA),
        option.i64_or_zero("CostItemCount"),
    )?;
    active.push(json!(id));
    if is_permanent {
        unlocks.push(json!(id));
        outer[ty] = json!({"unlockList": unlocks});
        state.set_value(&["rlv2", "outer", THEME, "collect", "nodeUpgrade"], outer)?;
    }
    current["module"]["nodeUpgrade"]["nodeTypeInfoMap"][ty] = json!({
        "upgradeList": active, "currUpgradeIndex": unlocks.len() as i64 - 1,
        "tempUpgrade": if unlocks.len() == PERMANENT_LEVELS { temp.as_deref().unwrap_or_default() } else { "" },
    });
    if id == "node_update_5" {
        if let Some(zones) = current["map"]["zones"].as_object_mut() {
            for zone in zones.values_mut() {
                open_rest_routes(zone);
            }
        }
    }
    run_counter_add(
        state,
        &[
            "sarkaz",
            if is_permanent {
                "permUpgrade"
            } else {
                "tempUpgrade"
            },
        ],
        1,
    );
    rogue_4_mechanics::write_current(state, current)?;
    Ok(Vec::new())
}

pub(in crate::rlv2) fn on_enter(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    node_type: i64,
    now: i64,
) -> RuleResult {
    let (ty, _) = some_or!(TYPES.into_iter().find(|(_, node)| *node == node_type), return Ok(()));
    match deepened(current, ty) {
        Some("temp_update_1") => add_property_i64(&mut current["player"], "shield", 3),
        Some("temp_update_6") => {
            add_property_i64(&mut current["player"], "gold", 3);
            run_counter_add(state, &["sarkaz", "goldGained"], 3);
        }
        Some(id @ ("temp_update_7" | "temp_update_8" | "temp_update_9")) => {
            let kind = match id {
                "temp_update_7" => rogue_4_mechanics::WISH,
                "temp_update_8" => rogue_4_mechanics::INSPIRATION,
                _ => rogue_4_mechanics::IDEA_TYPE,
            };
            let mut rng = SeededRng::new(crate::rlv2::random::RunRandom::next(state, crate::rlv2::random::RngDomain::Mechanism, &["rogue_4/upgrade", id])?);
            if let Some(id) = rogue_4_mechanics::random_fragment(pkg, Some(kind), &mut rng) {
                rogue_4_mechanics::add_fragment(state, pkg, current, &id, now)?;
            }
        }
        _ => {}
    }
    Ok(())
}

// 刷出安全的角落时开通双向边，之后刷新为其他节点也不收回。
pub(super) fn open_rest_routes(zone: &mut Value) {
    let nodes = some_or!(zone["nodes"].as_object_mut(), return);
    let positions: std::collections::BTreeMap<_, _> = nodes.values().filter_map(|node| {
        let pos = &node["pos"];
        Some(((pos["x"].as_i64()?, pos["y"].as_i64()?), node["type"] == EV_REST))
    }).collect();
    for node in nodes.values_mut() {
        if node["zone_end"] == true {
            continue;
        }
        let (Some(x), Some(y)) = (node["pos"]["x"].as_i64(), node["pos"]["y"].as_i64()) else {
            continue;
        };
        let rest = node["type"] == EV_REST;
        let Some(next) = node["next"].as_array_mut() else { continue };
        for ty in [y - 1, y + 1] {
            if !positions.get(&(x, ty)).is_some_and(|other| rest || *other) {
                continue;
            }
            if let Some(edge) = next.iter_mut().find(|edge| edge["x"] == x && edge["y"] == ty) {
                *edge = json!({"x":x, "y":ty});
            } else {
                next.push(json!({"x":x, "y":ty}));
            }
        }
        next.sort_by_key(|edge| (edge["x"].as_i64(), edge["y"].as_i64()));
    }
}

pub(in crate::rlv2) fn rest_options(current: &Value) -> ([u8; 6], usize, bool) {
    let improved = |id, base, upgrade| if unlocked(current, "REST", id) { upgrade } else { base };
    let options = [
        improved("node_update_1", 1, 5),
        2,
        3,
        improved("node_update_4", 4, 6),
        improved("node_update_2", 7, 8),
        improved("node_update_3", 9, 10),
    ];
    let temp = deepened(current, "REST");
    (options, if temp == Some("temp_update_2") { 5 } else { 3 }, temp == Some("temp_update_3"))
}

pub(in crate::rlv2) fn rest_reward(choice: &str) -> Option<Vec<(String, i64)>> {
    let (_, suffix) = choice.strip_prefix("choice_ro4_rest")?.split_once('_')?;
    let rows: &[(&str, i64)] = match suffix {
        "1" => &[("rogue_4_hpmax", 3)],
        "2" => &[("rogue_4_upgrade_ticket_all", 1)],
        "3" => &[("rogue_4_population", 3)],
        "4" => &[("rogue_4_squad_capacity", 1)],
        "5" => &[("rogue_4_hpmax", 3), ("rogue_4_disaster_change", 1)],
        "6" => &[("rogue_4_squad_capacity", 2)],
        "7" => &[(rogue_4_mechanics::IDEA, 2)],
        "8" => &[(rogue_4_mechanics::IDEA, 3)],
        "9" => &[("rogue_4_max_weight", 2)],
        "10" => &[("rogue_4_max_weight", 3)],
        _ if super::story::trade_badge(choice) => &[
            ("rogue_4_population", 3), ("rogue_4_max_weight", 3), ("rogue_4_upgrade_ticket_all", 1),
        ],
        _ if matches!(choice, "choice_ro4_rest3_11" | "choice_ro4_rest6_12") => {
            &[("rogue_4_recruit_ticket_all", 1)]
        }
        _ => return None,
    };
    Some(
        rows.iter()
            .map(|(id, count)| ((*id).to_owned(), *count))
            .collect(),
    )
}

pub(in crate::rlv2) mod refresh {
    use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
    use dtnext_rules_core::prelude::*;
    use crate::rlv2::*;

    fn pool<'a>(detail: &Record<'a>, zone: &str) -> Option<dtnext_data::List<'a>> {
        detail.dict_record("RollNodeData", zone)?.list("Groups")
    }

    pub(in crate::rlv2) fn forced_shop(
        state: &mut PlayerState,
        pkg: &Package,
        current: &Value,
        zone: &str,
    ) -> Option<i64> {
        if crate::ext::ext_get_i64(state, &["rlv2", "run", "sarkaz", "shopRefresh", zone]) == Some(1) {
            return None;
        }
        rogue_4_mechanics::buffs(pkg, current)
            .filter(|buff| {
                buff.key == "zone_node_refresh"
                    && buff.text("node_type").as_deref() == Some("BATTLE_SHOP")
            })
            .filter_map(|buff| buff.num("cost"))
            .map(|cost| (cost as i64).max(0))
            .min()
    }

    pub(in crate::rlv2) fn mark_shop_used(state: &mut PlayerState, zone: &str) -> RuleResult {
        crate::ext::ext_set_i64(state, &["rlv2", "run", "sarkaz", "shopRefresh", zone], 1)?;
        Ok(())
    }

    pub(in crate::rlv2) fn project(state: &mut PlayerState, pkg: &Package, current: &Value, zone: &mut Value) {
        if crate::rlv2::rogue_4::upgrade::unlocked(current, "REST", "node_update_5") {
            crate::rlv2::rogue_4::upgrade::open_rest_routes(zone);
        }
        let count = rogue_4_mechanics::buff_amount(pkg, current, "add_node_refresh_count", "count");
        let base = i64::from(crate::rlv2::rogue_4_challenge::id(current) != Some(5));
        let free_shop = zone["id"]
            .as_str()
            .and_then(|id| forced_shop(state, pkg, current, id));
        if let Some(nodes) = zone["nodes"].as_object_mut() {
            for node in nodes.values_mut() {
                let shop = node["type"].as_i64() == Some(EV_BATTLE_SHOP);
                if let Some(refresh) = node.get_mut("refresh").and_then(Value::as_object_mut) {
                    let used = refresh["usedCount"].i64_or_zero();
                    refresh.insert("count".into(), json!((base + count).max(0)));
                    let price = free_shop
                        .filter(|_| !shop)
                        .unwrap_or_else(|| cost(pkg, current, used));
                    refresh.insert("cost".into(), json!(price));
                }
            }
        }
    }

    pub(in crate::rlv2) fn refresh_projection(state: &mut PlayerState, pkg: &Package, current: &mut Value) {
        let mut map = current["map"].take();
        if let Some(zones) = map.get_mut("zones").and_then(Value::as_object_mut) {
            for zone in zones.values_mut() {
                project(state, pkg, current, zone);
            }
        }
        current["map"] = map;
    }

    pub(in crate::rlv2) fn cost(pkg: &Package, current: &Value, used: i64) -> i64 {
        let used = used.max(0) as usize;
        rogue_4_mechanics::buffs(pkg, current)
            .filter(|buff| buff.key == "set_node_refresh_cost")
            .filter_map(|buff| buff.text("cost"))
            .filter_map(|schedule| {
                let costs: Vec<_> = schedule
                    .split(',')
                    .filter_map(|entry| entry.parse::<i64>().ok())
                    .collect();
                costs.get(used).or_else(|| costs.last()).copied()
            })
            .min()
            .unwrap_or(1)
            .max(0)
    }

    pub(in crate::rlv2) fn pick(
        state: &mut PlayerState,
        pkg: &Package,
        detail: &Record<'_>,
        current: &Value,
        zone: &str,
        previous: i64,
        rng: &mut SeededRng,
    ) -> Option<i64> {
        let groups = pool(detail, zone)?;
        let unlocked = crate::rlv2::development::run_nodes(state, rogue_4_mechanics::THEME);
        let weights: std::collections::BTreeMap<_, _> = rogue_4_mechanics::buffs(pkg, current)
            .filter(|buff| buff.key == "set_node_refresh_weight")
            .filter_map(|buff| {
                Some((
                    buff.text("node_type")?,
                    buff.num("weight")?.max(0.0) as usize,
                ))
            })
            .collect();
        let mut candidates = Vec::new();
        let mut total = 0usize;
        for index in 0..groups.len() {
            let Some((name, kind)) = groups
                .table(index)
                .and_then(|entry| Some((entry.str("Key")?, entry.table("Value")?.i64("NodeType")?)))
            else {
                continue;
            };
            if kind == previous
                || !matches!(kind, 1 | 2 | 16 | 32 | 512 | 1024 | 2048)
                || kind == EV_SACRIFICE && native_growth::amount(pkg, rogue_4_mechanics::THEME, unlocked.as_ref(), Growth::Sacrifice, None) == 0
                || kind == EV_EXPEDITION && native_growth::amount(pkg, rogue_4_mechanics::THEME, unlocked.as_ref(), Growth::Expedition, None) == 0
            {
                continue;
            }
            let weight = weights.get(name).copied().unwrap_or(1);
            total += weight;
            candidates.push((kind, total));
        }
        if total == 0 {
            return None;
        }
        let roll = rng_below(rng, total);
        candidates
            .into_iter()
            .find_map(|(kind, end)| (roll < end).then_some(kind))
    }
}
