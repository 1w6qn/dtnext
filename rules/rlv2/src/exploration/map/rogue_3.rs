pub(crate) mod investigation;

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

pub(crate) fn generate_rogue_3_portal_zone(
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
