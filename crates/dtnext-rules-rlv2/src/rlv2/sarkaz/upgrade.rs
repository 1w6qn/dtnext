use super::super::sarkaz_mechanics::{self, THEME};
use super::super::*;

const PERMANENT_LEVELS: usize = 5;

const TYPES: [(&str, i64); 3] = [
    ("REST", EV_REST),
    ("BATTLE_SHOP", EV_BATTLE_SHOP),
    ("ALCHEMY", sarkaz_mechanics::EV_ALCHEMY),
];

fn types(pkg: &Package) -> Option<dtnext_data::List<'_>> {
    pkg.record(RLV2_TABLE, RLV2_MODULES, THEME)?
        .table("NodeUpgrade")?
        .list("NodeUpgradeDataMap")
}

/// Author the full template's durable impression collection. Normal purchases
/// additionally cost ideas on a reachable live node; a fresh template has no
/// such run and must not invent one, its resources, or any temporary upgrade.
pub fn seed_template_sarkaz_node_upgrades(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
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
    if !seeded.is_object() {
        return Err(RuleError::internal("Invalid Sarkaz impression collection"));
    }
    for (ty, _) in TYPES {
        let invalid = || RuleError::internal(format!("Invalid Sarkaz permanent node upgrades: {ty}"));
        let row = sarkaz_mechanics::dict_entry(rows, ty).ok_or_else(invalid)?;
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
    upgrades[ty]["unlockList"]
        .as_array()
        .into_iter()
        .flatten()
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
) -> Result<(), RuleError> {
    let Some(rows) = types(pkg) else {
        return Ok(());
    };
    let mut outer = state
        .get(&["rlv2", "outer", THEME, "collect", "nodeUpgrade"])
        .unwrap_or_else(|| json!({}));
    let mut info = Map::new();
    for (ty, _) in TYPES {
        let Some(row) = sarkaz_mechanics::dict_entry(rows, ty) else {
            continue;
        };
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
    let Some((_, wanted)) = TYPES.into_iter().find(|(name, _)| *name == ty) else {
        return false;
    };
    let cursor = &current["player"]["cursor"];
    let zone = cursor["zone"].as_i64().unwrap_or(0).to_string();
    let Some(nodes) = current["map"]["zones"][&zone]["nodes"].as_object() else {
        return false;
    };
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
) -> Result<Vec<Value>, RuleError> {
    let mut current = sarkaz_mechanics::current(state)?;
    if current["game"]["mode"].as_str() != Some("NORMAL")
        || current["player"]["state"].as_str() != Some("WAIT_MOVE")
        || !next_node_has_type(&current, ty)
    {
        return Err(RuleError::bad_request("当前没有可重建的印象节点"));
    }
    let row = types(pkg)
        .and_then(|rows| sarkaz_mechanics::dict_entry(rows, ty))
        .ok_or_else(|| RuleError::bad_request("未知印象重建节点"))?;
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
        })
        .ok_or_else(|| RuleError::bad_request("缺少印象重建配置"))?;
    let option = list.records()
        .find(|entry| {
            if is_permanent {
                entry.i64("NodeLevel") == Some(unlocks.len() as i64 + 1)
            } else {
                entry.str("UpgradeId") == temp.as_deref()
            }
        })
        .ok_or_else(|| RuleError::bad_request("没有可用的印象重建配置"))?;
    let id = option
        .str("UpgradeId")
        .ok_or_else(|| RuleError::bad_request("未知印象重建效果"))?;
    if active.iter().any(|value| value.as_str() == Some(id)) {
        return Err(RuleError::bad_request("本次探索已完成该节点印象加深"));
    }
    sarkaz_mechanics::consume_item(
        &mut current,
        option.str("CostItemId").unwrap_or(sarkaz_mechanics::IDEA),
        option.i64("CostItemCount").unwrap_or(0),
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
    sarkaz_mechanics::write_current(state, current)?;
    Ok(Vec::new())
}

pub(in crate::rlv2) fn on_enter(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    node_type: i64,
    now: i64,
) -> Result<(), RuleError> {
    let Some((ty, _)) = TYPES.into_iter().find(|(_, node)| *node == node_type) else {
        return Ok(());
    };
    match deepened(current, ty) {
        Some("temp_update_1") => add_property_i64(&mut current["player"], "shield", 3),
        Some("temp_update_6") => {
            add_property_i64(&mut current["player"], "gold", 3);
            run_counter_add(state, &["sarkaz", "goldGained"], 3);
        }
        Some(id @ ("temp_update_7" | "temp_update_8" | "temp_update_9")) => {
            let kind = match id {
                "temp_update_7" => sarkaz_mechanics::WISH,
                "temp_update_8" => sarkaz_mechanics::INSPIRATION,
                _ => sarkaz_mechanics::IDEA_TYPE,
            };
            let mut rng = SeededRng::new(seed(now, THEME, id));
            if let Some(id) = sarkaz_mechanics::random_fragment(pkg, Some(kind), &mut rng) {
                sarkaz_mechanics::add_fragment(state, pkg, current, &id, now)?;
            }
        }
        _ => {}
    }
    Ok(())
}

// 刷出安全的角落时开通双向边，之后刷新为其他节点也不收回。
pub(super) fn open_rest_routes(zone: &mut Value) {
    let Some(nodes) = zone["nodes"].as_object_mut() else {
        return;
    };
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
        "7" => &[(sarkaz_mechanics::IDEA, 2)],
        "8" => &[(sarkaz_mechanics::IDEA, 3)],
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

#[cfg(test)]
mod template_upgrade_tests {
    use super::*;

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE with CN 2.8.01 e79 resources"]
    fn permanent_impressions_use_native_outer_and_run_projection() -> Result<(), RuleError> {
        let package = Package::open(std::env::var_os("DTNEXT_REGRESSION_PACKAGE").expect("e79 package"))?;
        let now = 1_797_650_000;
        let mut ordinary = PlayerState::default_minimal();
        let before = ordinary.storage_bytes();
        seed_template_sarkaz_node_upgrades(&mut ordinary, &package, now)?;
        assert_eq!(ordinary.storage_bytes(), before, "an unopened topic stays untouched");

        let unlock = package.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
            .and_then(|table| table.table("Constant")?.str("RogueSystemUnlockStage"))
            .expect("native topic unlock stage");
        let mut stage = ordinary.dungeon_stage_entry_with_defaults(unlock);
        stage.set(dtnext_state::DungeonStageField::State, 3);
        ordinary.put_dungeon_stage_entry(stage)?;
        let detail = package.record(RLV2_TABLE, RLV2_DETAILS, THEME).expect("Sarkaz detail");
        sarkaz_progress::initialise_outer(&mut ordinary, &package, &detail, now)?;
        let mut full = ordinary.fork();

        seed_template_sarkaz_node_upgrades(&mut full, &package, now)?;
        let seeded = full.storage_bytes();
        seed_template_sarkaz_node_upgrades(&mut full, &package, now)?;
        assert_eq!(full.storage_bytes(), seeded);
        sarkaz_progress::initialise_outer(&mut full, &package, &detail, now)?;
        let mut full_run = json!({"module":{}});
        initialise(&mut full, &package, &mut full_run, now)?;
        let mut ordinary_run = json!({"module":{}});
        initialise(&mut ordinary, &package, &mut ordinary_run, now)?;
        for (ty, _) in TYPES {
            let outer = full.get(&["rlv2", "outer", THEME, "collect", "nodeUpgrade", ty]).unwrap();
            let rows = types(&package).and_then(|rows| sarkaz_mechanics::dict_entry(rows, ty)).unwrap();
            let native = info(&full_run, ty);
            assert_eq!(outer.as_object().unwrap().len(), 1);
            assert_eq!(outer["unlockList"], native["upgradeList"]);
            assert_eq!(outer["unlockList"].as_array().unwrap().len(), PERMANENT_LEVELS);
            assert_eq!(native["currUpgradeIndex"], 4);
            let temp = native["tempUpgrade"].as_str().expect("native temporary roll");
            assert!(rows.list("TempItemList").unwrap().records().any(|row| row.str("UpgradeId") == Some(temp)));
            assert!(!unlocked(&full_run, ty, temp), "a native roll is not a purchased upgrade");
            assert_eq!(info(&ordinary_run, ty)["upgradeList"], json!([]));
            assert_eq!(info(&ordinary_run, ty)["tempUpgrade"], "");
        }
        assert!(common::current_theme(&mut full).is_none());
        Ok(())
    }
}
