use super::*;

pub(super) fn opening_heights(cols: &ColumnMaps, seed: u64) -> Vec<usize> {
    // 抓包 6 份样本只有 2/3/2、2/3/3、2/2/3 三种列高组合（节点数 9 或 10），
    // 从不存在 2/2 的中间列：h1 偏向 3，h1=2 时 h2 强制 3。
    let mut rng = Rng::new(seed, "map|y_size|rogue_3|1|1");
    let h1 = if rng.chance(percent(cols.rogue_3_opening.first_tall_percent)) { 3 } else { 2 };
    let mut rng = Rng::new(seed, "map|y_size|rogue_3|1|2");
    let h2 = if h1 == 2 {
        3
    } else if rng.chance(percent(cols.rogue_3_opening.second_tall_percent)) {
        3
    } else {
        2
    };
    vec![2, h1, h2, 2]
}

pub(super) fn opening(cols: &ColumnMaps, detail: &Record<'_>, seed: u64, rules: &FloorConfig) -> Grid {
    let mut grid = Grid::new(seed, 1, opening_heights(cols, seed));
    let normal = stage_pool(detail, "ro3_n_1_");
    let n = normal.len();
    if n > 0 {
        let i1 = Rng::new(seed, "map|normal_stage|rogue_3|1|0|0").below(n);
        let i2_raw = Rng::new(seed, "map|normal_stage|rogue_3|1|0|1").below(n);
        let i2 = if i2_raw == i1 { (i1 + 1) % n } else { i2_raw };
        grid.set_stage(0, 0, normal[i1].clone());
        grid.set_stage(0, 1, normal[i2].clone());
    }
    grid.set_type(0, 0, BATTLE_NORMAL);
    grid.set_type(0, 1, BATTLE_NORMAL);
    for x in 1..=2 {
        for y in 0..grid.columns[x].len() {
            let mut rng = Rng::new(seed, &format!("map|node_type|rogue_3|1|{x}|{y}"));
            let ty = pick_weighted(&mut rng, column_weights(cols, "rogue_3", 1), rules);
            grid.set_type(x, y, ty);
        }
    }
    grid.set_type(3, 0, BATTLE_SHOP);
    grid.set_type(3, 1, BATTLE_SHOP);
    for y in 0..2 {
        assign_shop_stage(cols, &mut grid, detail, "rogue_3", 1, 3, y);
    }
    grid.build_edges(cols, false, Vertical::From(1), rules);
    for x in 1..=2 {
        for y in 0..grid.columns[x].len() {
            list_assign_battle_stage(&mut grid, detail, "rogue_3", 1, seed, x, y);
        }
    }
    grid.mask_column_truth();
    grid.set_zone_end(3, 0);
    grid.set_zone_end(3, 1);
    grid
}

fn list_assign_battle_stage(
    grid: &mut Grid,
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    seed: u64,
    x: usize,
    y: usize,
) {
    let ty = grid.columns[x][y].kind;
    assign_battle_stage(grid, detail, theme, zone, seed, x, y, ty);
}

fn grid_rogue_3_zone(cols: &ColumnMaps, detail: &Record<'_>, zone: i64, seed: u64, rules: &FloorConfig) -> Grid {
    let (columns, max_branch, tail) = cols.draw_floor("rogue_3", zone);
    let (columns, max_branch) = (*columns, *max_branch);
    let heights = if zone == 6 {
        vec![1, 2, 2]
    } else {
        zone_heights(seed, "rogue_3", zone, columns - 1, max_branch, rules)
    };
    let mut grid = ColumnDraw {cols,theme:"rogue_3",detail,zone,seed,rules}.build(heights, tail, Vertical::From(1), |grid| {
        if zone >= 6 {
            grid.set_type(0, 0, BATTLE_SHOP);
            assign_shop_stage(cols, grid, detail, "rogue_3", zone, 0, 0);
            if zone == 6 {
                grid.set_type(1, 0, REST);
                grid.set_type(1, 1, INCIDENT);
                grid.set_type(2, 1, BATTLE_ELITE);
                list_assign_battle_stage(grid, detail, "rogue_3", 6, seed, 2, 1);
            }
            grid.set_type(2, 0, BATTLE_NORMAL);
            list_assign_battle_stage(grid, detail, "rogue_3", 6, seed, 2, 0);
        }
    });
    grid.mask_column_truth();
    grid
}

pub(in crate::rlv2) fn generate_rogue_3_portal_zone(
    cols: &ColumnMaps,
    detail: &Record<'_>,
    zone_id: &str,
    zone_index: i64,
    seed: u64,
    pool_config: Option<&RunPoolConfig>,
) -> Option<(Value, Value)> {
    detail.dict_record("Zones", zone_id)?;
    let mut parts = zone_id.strip_prefix("zone_s_")?.split('_');
    let floor = parts.next()?.parse::<i64>().ok().filter(|floor| (2..=6).contains(floor))?;
    let layout = parts.next()?;
    let heights = cols.rogue_3_portal_heights.get(layout)?.clone();
    let mut grid = Grid::new(seed, zone_index, heights);
    let last = grid.columns.len() - 1;
    let mut fixed_rng = Rng::new(seed, &format!("portal|types|{zone_index}"));
    for (x, column) in grid.columns.iter_mut().enumerate() {
        for (y, node) in column.iter_mut().enumerate() {
            let mut rng = Rng::new(seed, &format!("sami|portal|{zone_id}|{x}|{y}"));
            node.kind = match zone_id {
                "zone_s_3_1a_1" => match (x, y) {
                    (0, 0) | (1, 2) => BATTLE_ELITE,
                    (0, 1) => BATTLE_NORMAL,
                    (1, 0) => [EXPEDITION, BATTLE_ELITE][fixed_rng.below(2)],
                    _ => [EXPEDITION, BATTLE_NORMAL][fixed_rng.below(2)],
                },
                "zone_s_2_2a_2" => match (x, y) {
                    (0, 1) | (2, _) => REST,
                    _ => INCIDENT,
                },
                _ => match (layout, x) {
                    ("2b", _) => BATTLE_SHOP,
                    ("2a" | "2c", _) => [INCIDENT, REST, SACRIFICE][rng.below(3)],
                    ("3a", x) if x == last => WISH,
                    (id, x) if id.starts_with('3') || x == 0 => [BATTLE_NORMAL, BATTLE_ELITE][rng.below(2)],
                    (_, x) if x == last => [INCIDENT, ENTERTAINMENT][rng.below(2)],
                    _ => [BATTLE_NORMAL, INCIDENT, REST, EXPEDITION][rng.below(4)],
                },
            };
            node.stage = portal_stage(cols, detail, floor, node.kind, seed, zone_index, &format!("{x}:{y}"), pool_config);
            node.zone_end = x == last;
        }
    }
    match zone_id {
        "zone_s_3_1a_1" => {
            for node in &mut grid.columns[1] {
                node.visibility = Some(2);
            }
            grid.add_edge(0, 0, 1, 0, false);
            grid.add_edge(0, 0, 1, 1, false);
            grid.add_edge(0, 1, 1, 2, false);
        }
        "zone_s_2_2a_2" => {
            for y in 0..2 {
                for x in 1..=2 {
                    grid.columns[x][y].visibility = Some(1);
                    grid.add_edge(x - 1, y, x, y, false);
                }
            }
        }
        _ => {
            grid.mask_column_truth();
            grid.build_edges(cols, false, Vertical::None, &FloorConfig::default());
        }
    }
    Some(project_rogue_3_portal(grid, zone_id))
}

fn project_rogue_3_portal(mut grid: Grid, zone_id: &str) -> (Value, Value) {
    if let Some((layout, suffix)) = zone_id.rsplit_once('_') {
        let variation = if layout.ends_with("_2b") {
            "variation_shop".to_owned()
        } else if layout.ends_with("_2a") || layout.ends_with("_2c") {
            "variation_shelter".to_owned()
        } else {
            format!("variation_{suffix}")
        };
        grid.variation = vec![variation];
    }
    let truth = grid.truth();
    (grid.into_zone_with_id(zone_id), truth)
}
fn portal_stage(
    cols: &ColumnMaps,
    detail: &Record<'_>,
    floor: i64,
    node_type: i64,
    seed: u64,
    zone_index: i64,
    node_key: &str,
    pool_config: Option<&RunPoolConfig>,
) -> Option<String> {
    let (prefix, kind) = match node_type {
        BATTLE_SHOP => return shop_stage(cols, detail, "rogue_3", floor),
        BATTLE_NORMAL => ("n", PoolKind::StageNormal),
        BATTLE_ELITE => ("e", PoolKind::StageElite),
        _ => return None,
    };
    let pool = stage_pool(detail, &format!("ro3_{prefix}_{floor}_"));
    if let Some(config) = pool_config.filter(|config| config.has_pool(kind)) {
        return weighted_stage(
            &pool,
            config,
            kind,
            seed,
            &format!("portal|stage|{zone_index}|{node_key}"),
        );
    }
    let mut rng = Rng::new(seed, &format!("portal|stage|{zone_index}|{node_key}"));
    pick_stage(&mut rng, &pool)
}

pub(super) fn draw(cols: &ColumnMaps, detail: &Record<'_>, zone: i64, seed: u64, floor: &FloorConfig) -> RuleResult<Grid> {
    Ok(grid_rogue_3_zone(cols, detail, zone, seed, floor))
}

pub(in crate::rlv2) mod investigation {
    //! Custom Sami investigation layouts, kept separate from the selected package's stage list.
    use crate::rlv2::map::*;

    #[derive(Clone, Copy)]
    enum Slot {
        Fixed(i64),
        Combat,
        Event,
        Any,
    }

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub(in crate::rlv2) struct Routes {
        scope: String,
        routes: std::collections::BTreeMap<u8, std::collections::BTreeMap<i64, Vec<Slot>>>,
        combat_multiplier: i64,
        elite_multiplier: i64,
        other_floor_percent: u8,
    }

    impl<'de> serde::Deserialize<'de> for Slot {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            #[derive(serde::Deserialize)]
            #[serde(untagged)]
            enum Input { Fixed(i64), Draw(String) }
            match <Input as serde::Deserialize>::deserialize(d)? {
                Input::Fixed(k) if k > 0 => Ok(Slot::Fixed(k)),
                Input::Draw(s) if s == "combat" => Ok(Slot::Combat),
                Input::Draw(s) if s == "event" => Ok(Slot::Event),
                _ => Err(serde::de::Error::custom("invalid investigation slot")),
            }
        }
    }

    pub(in crate::rlv2) fn decode_investigation(row: &serde_json::Value) -> RuleResult<Routes> {
        let r: Routes = serde::Deserialize::deserialize(row).map_err(|e| RuleError::internal(format!("萨米自定义调查路线配置无效：{e}")))?;
        (r.scope == "explicit-custom-layouts" && (1..=10000).contains(&r.combat_multiplier)
            && (1..=10000).contains(&r.elite_multiplier) && r.other_floor_percent <= 100
            && r.routes.values().flat_map(|floors| floors.values()).all(|l| !l.is_empty())).then_some(r).or_internal("萨米自定义调查路线配置无效")
    }


    fn columns(cols: &ColumnMaps, routes: &Routes, id: u8, floor: i64, seed: u64, rules: &FloorConfig) -> Vec<(Slot, usize)> {
        if let Some(route) = routes.routes.get(&id).and_then(|by_floor| by_floor.get(&floor)) {
            return route.iter().map(|&slot| (slot, 1)).collect();
        }
        let mut heights = match floor {
            1 => rogue_3::opening_heights(cols, seed),
            2 => zone_heights(seed, "rogue_3", floor, 3, 3, rules),
            3 | 4 => zone_heights(seed, "rogue_3", floor, 4, 4, rules),
            _ => zone_heights(seed, "rogue_3", floor, 5, 4, rules),
        };
        if floor == 1 {
            heights.pop();
        }
        if id == 13 {
            heights.resize(9, 2);
        }
        if id == 10 {
            heights.push(2);
            for height in &mut heights {
                *height = (*height).min(2);
            }
        }
        let (tail, width) = match floor {
            1 if id != 3 => (BATTLE_SHOP, 2),
            1 | 2 => (WISH, 2),
            4 => (WISH, 3),
            _ => (BATTLE_BOSS, 1),
        };
        let last = heights.len();
        let mut columns = Vec::new();
        for (x, height) in heights.into_iter().enumerate() {
            let slot = match id {
                // 从末端倒排，保证固定商店、得偿所愿和首领也参与交替。
                7 if (last - x) % 2 == usize::from(tail != BATTLE_BOSS) => Slot::Combat,
                7 => Slot::Event,
                12 if floor % 2 == 1 => Slot::Combat,
                12 => Slot::Event,
                _ if floor == 1 && x == 0 => Slot::Fixed(BATTLE_NORMAL),
                _ => Slot::Any,
            };
            columns.push((slot, height));
        }
        columns.push((Slot::Fixed(tail), width));
        columns
    }

    fn draw(cols: &ColumnMaps, routes: &Routes, slot: Slot, id: u8, floor: i64, rng: &mut Rng, rules: &FloorConfig) -> i64 {
        if let Slot::Fixed(ty) = slot {
            return ty;
        }
        let mut weights = Vec::new();
        for &(ty, mut weight) in column_weights(cols, "rogue_3", floor) {
            let combat = matches!(ty, BATTLE_NORMAL | BATTLE_ELITE);
            if matches!(ty, UNKNOWN | STORY_HIDDEN)
                || (id == 3 && ty == BATTLE_SHOP)
                || (combat && matches!(slot, Slot::Event))
                || (!combat && matches!(slot, Slot::Combat))
            {
                continue;
            }
            if id == 2 && combat {
                weight *= routes.combat_multiplier;
            } else if matches!(id, 5 | 9) && ty == BATTLE_ELITE {
                weight *= routes.elite_multiplier;
            }
            weights.push((ty, weight));
        }
        pick_weighted(rng, &weights, rules)
    }

    pub(in crate::rlv2) fn generate_investigation(
        local: &crate::rlv2::catalog::Catalog,
        detail: &Record<'_>,
        id: u8,
        floor: i64,
        seed: u64,
        config: Option<&RunMapConfig>,
        pools: Option<&RunPoolConfig>,
    ) -> RuleResult<(Value, Option<Value>)> {
        RuleError::reject_if(!(1..=5).contains(&floor), "深入调查层号无效")?;
        let default = FloorConfig::default();
        let rules = config.and_then(|c| c.floor(floor)).unwrap_or(&default);
        let seed = map_seed(seed, &format!("map|investigation|{id}|{floor}"));
        let cols = &local.columns;
        let routes = &local.investigation;
        let layout = columns(cols, routes, id, floor, seed, rules);
        let heights = layout.iter().map(|&(_, height)| height).collect();
        let mut grid = Grid::new(seed, floor, heights);
        for (x, &(slot, height)) in layout.iter().enumerate() {
            for y in 0..height {
                let key = format!("investigation|{x}|{y}");
                let mut rng = Rng::new(seed, &key);
                let ty = draw(cols, routes, slot, id, floor, &mut rng, rules);
                grid.set_type(x, y, ty);
                if ty == BATTLE_SHOP {
                    assign_shop_stage(cols, &mut grid, detail, "rogue_3", floor, x, y);
                } else if id == 6 && ty == BATTLE_NORMAL {
                    // 护卫者仍计作普通节点，只有关卡和熟练度使用首领规则。
                    grid.set_stage(x, y, format!("ro3_b_{}", 1 + rng.below(3)));
                } else if matches!(ty, BATTLE_NORMAL | BATTLE_ELITE) {
                    let source = if id == 8 && rng.chance(percent(routes.other_floor_percent)) {
                        (floor + rng.below(4) as i64) % 5 + 1
                    } else {
                        floor
                    };
                    let (prefix, kind) = if ty == BATTLE_NORMAL {
                        ("n", PoolKind::StageNormal)
                    } else {
                        ("e", PoolKind::StageElite)
                    };
                    let pool = stage_pool(detail, &format!("ro3_{prefix}_{source}_"));
                    let stage = match pools.filter(|p| p.has_pool(kind)) {
                        Some(p) => weighted_stage(&pool, p, kind, seed, &key),
                        None => pick_stage(&mut rng, &pool),
                    }
                    .or_internal("深入调查作战池为空")?;
                    grid.set_stage(x, y, stage);
                }
                if x + 1 == layout.len() {
                    grid.set_zone_end(x, y);
                }
            }
        }
        grid.mask_column_truth();
        let vertical = match id {
            7 => Vertical::None,
            10 => Vertical::ChanceFrom(1, 0.5),
            _ => Vertical::From(1),
        };
        grid.build_edges(cols, false, vertical, rules);
        let truth = grid.truth();
        Ok((grid.into_zone(), Some(truth)))
    }
}
