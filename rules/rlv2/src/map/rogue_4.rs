use super::*;

pub(super) fn opening(cols: &ColumnMaps, detail: &Record<'_>, seed: u64, rules: &FloorConfig) -> Grid {
    let mut rng = Rng::new(seed, "map|rogue4|first-floor");
    let heights = vec![2, 2 + rng.below(2), 2 + rng.below(2), 1];
    let mut grid = Grid::new(seed, 1, heights.clone());
    let normal = stage_pool(detail, "ro4_n_1_");
    let elite = stage_pool(detail, "ro4_e_1_");
    for (x, height) in heights.into_iter().take(3).enumerate() {
        for y in 0..height {
            let kind = if x == 0 { BATTLE_NORMAL } else {
                pick_uniform(&mut rng, &[BATTLE_NORMAL, BATTLE_ELITE, INCIDENT], rules)
            };
            grid.set_type(x, y, kind);
            let pool = match kind {
                BATTLE_NORMAL => &normal,
                BATTLE_ELITE => &elite,
                _ => continue,
            };
            if let Some(stage) = pick_stage(&mut rng, pool) {
                grid.set_stage(x, y, stage);
            }
        }
    }
    grid.set_type(3, 0, BATTLE_SHOP);
    assign_shop_stage(cols, &mut grid, detail, "rogue_4", 1, 3, 0);
    grid.set_zone_end(3, 0);
    grid.build_edges(cols, false, Vertical::ChanceFrom(1, percent(cols.edge_percent.rogue_4_vertical)), rules);
    grid
}

/// 层尾依据抓包。第六层缺少样本，暂按第七层处理。
type R4Column = Option<Vec<i64>>;

fn rogue_4_layout(d: &listed::ColumnMaps, zone: i64) -> &[R4Column] {
    let key = zone.to_string();
    let key = d.rogue_4_layout_alias.get(&key).unwrap_or(&key);
    d.rogue_4_layouts.get(key).unwrap_or(&d.rogue_4_layouts["other"])
}

fn rogue_4_allowed(d: &listed::ColumnMaps, zone: i64, ty: i64) -> bool {
    d.rogue_4_draw_kinds.contains(&ty) && !matches!((zone, ty), (2, DUEL | PORTAL) | (6 | 7, PORTAL))
}

pub(super) fn permits_random_node(d: &listed::ColumnMaps, zone: i64, ty: i64) -> bool {
    rogue_4_allowed(d, zone, ty) && rogue_4_layout(d, zone).iter().any(Option::is_none)
}

fn grid_rogue_4_zone_inner(
    cols: &ColumnMaps,
    detail: &Record<'_>, zone: i64, seed: u64, rules: &FloorConfig, travel: bool,
) -> Option<Grid> {
    let d = cols;
    let columns = rogue_4_layout(d, zone);
    let rows = |column: &R4Column| column.as_ref().map_or(cols.rogue_4_draw_height, Vec::len);
    let heights = columns.iter().map(rows).collect();
    let mut grid = Grid::new(seed, zone, heights);
    let mut normal = stage_pool(detail, &format!("ro4_n_{zone}_")).into_iter().cycle();
    let mut elite = stage_pool(detail, &format!("ro4_e_{zone}_")).into_iter().cycle();
    let mut duel = stage_pool(detail, "ro4_duel_");
    duel.retain(|id| id != "ro4_duel_b");
    let boss_pool = if zone <= 4 {
        bosses::middle(detail, "rogue_4", false)
    } else {
        bosses::ending(cols, detail, "rogue_4", &zone.to_string(), "").unwrap_or_default()
    };
    let mut boss_rng = Rng::new(seed, "map|rogue4|mid-boss");
    let boss = pick_stage(&mut boss_rng, &boss_pool);
    let mut required = match zone {
        3 => Some(SACRIFICE),
        5 => Some(DUEL),
        _ => None,
    };
    // 四层前四列恰有两列战斗，入口固定，另选一列。
    let battle_column = (zone == 4 && !travel).then(|| {
        Rng::new(seed, "map|rogue4|fourth-floor-battle-column").below(3) + 1
    });
    for (x, column) in columns.iter().enumerate() {
        let pool: Vec<_> = cols.rogue_4_draw_kinds.iter().copied()
            .filter(|&ty| rogue_4_allowed(d, zone, ty) && !(travel && ty == PORTAL))
            .filter(|&ty| battle_column.is_none_or(|battle| {
                matches!(ty, BATTLE_NORMAL | BATTLE_ELITE) == (x == battle)
            }))
            .collect();
        for y in 0..rows(column) {
            let ty = match column {
                Some(kinds) => kinds[y],
                None => {
                    let mut rng = Rng::new(seed, &format!("map|node_type|rogue_4|{zone}|{x}|{y}"));
                    let draw = pick_uniform(&mut rng, &pool, rules);
                    required.take().unwrap_or(draw)
                }
            };
            grid.set_type(x, y, ty);
            let stage = match ty {
                BATTLE_SHOP => shop_stage(cols, detail, "rogue_4", zone),
                BATTLE_NORMAL => normal.next(),
                BATTLE_ELITE => elite.next(),
                DUEL => {
                    let mut rng = Rng::new(seed, &format!("map|duel_stage|rogue_4|{zone}|{x}|{y}"));
                    pick_stage(&mut rng, &duel)
                }
                BATTLE_BOSS => Some(boss.clone()?),
                _ => None,
            };
            if let Some(stage) = stage {
                grid.set_stage(x, y, stage);
            }
            if x + 1 == columns.len() {
                grid.set_zone_end(x, y);
            }
        }
    }
    let vertical = if travel { Vertical::None } else { Vertical::ChanceFrom(1, percent(cols.edge_percent.rogue_4_vertical)) };
    grid.build_edges(cols, false, vertical, rules);
    let limit = match zone {
        2 => 3,
        3..=5 => 4,
        6 | 7 => 2,
        _ => 1,
    };
    for node in grid.columns.iter_mut().flatten() {
        node.next.truncate(limit);
    }
    Some(grid)
}

pub(in crate::rlv2) fn battle_pool(
    detail: &Record<'_>, floor: i64, kind: i64, include_adjacent: bool,
) -> Vec<String> {
    let tier = match kind {
        BATTLE_NORMAL => "n",
        BATTLE_ELITE => "e",
        _ => return Vec::new(),
    };
    let stages = |floor| stage_pool(detail, &format!("ro4_{tier}_{floor}_"));
    let mut pool = stages(floor);
    if include_adjacent {
        // 诡谲断章在第六层借用第五层的战斗，其余楼层借用下一层。
        pool.extend(stages(if floor == 6 { 5 } else { floor + 1 }));
    }
    pool
}

pub(in crate::rlv2) fn generate_rogue_4_hidden_zone(
    cols: &ColumnMaps,
    detail: &Record<'_>,
    zone_id: &str,
    zone_index: i64,
    source_floor: i64,
    seed: u64,
    layout_index: usize,
) -> Option<Value> {
    detail.dict_record("Zones", zone_id)?;
    if zone_id == "zone_portal_travel_1" {
        let mut grid = grid_rogue_4_zone_inner(cols, detail, 4, seed, &FloorConfig::default(), true)?;
        grid.zone = zone_index;
        return Some(grid.into_zone_with_id(zone_id));
    }
    let layout = cols.rogue_4_hidden.get(layout_index)?;
    let heights = layout.iter().map(|column| column.len()).collect::<Vec<_>>();
    let mut grid = Grid::new(seed, zone_index, heights);
    let floor = if layout_index == 4 { 4 } else { source_floor };
    let normal = battle_pool(detail, floor, BATTLE_NORMAL, layout_index < 4);
    let elite = battle_pool(detail, floor, BATTLE_ELITE, layout_index < 4);
    let mut duel = stage_pool(detail, "ro4_duel_");
    duel.retain(|id| id != "ro4_duel_b");
    for (x, column) in layout.iter().enumerate() {
        for (y, ty) in column.iter().enumerate() {
            grid.set_type(x, y, *ty);
            if x + 1 == layout.len() {
                grid.set_zone_end(x, y);
            }
            let pool = match ty {
                &SHOP => {
                    assign_shop_stage(cols, &mut grid, detail, "rogue_4", source_floor, x, y);
                    continue;
                }
                &BATTLE_NORMAL => &normal,
                &BATTLE_ELITE => &elite,
                &DUEL => &duel,
                &BATTLE_BOSS if layout_index == 4 => {
                    detail.dict_record("Stages", "ro4_t_7")?;
                    grid.set_stage(x, y, "ro4_t_7".to_owned());
                    continue;
                }
                &BATTLE_BOSS => return None,
                _ => continue,
            };
            let mut rng = Rng::new(seed, &format!("hidden-stage|{x}|{y}"));
            grid.set_stage(x, y, pick_stage(&mut rng, pool)?);
        }
    }
    grid.build_edges(cols, true, Vertical::None, &FloorConfig::default());
    Some(grid.into_zone_with_id(zone_id))
}

pub(super) fn draw(cols: &ColumnMaps, detail: &Record<'_>, zone: i64, seed: u64, floor: &FloorConfig) -> RuleResult<Grid> {
    grid_rogue_4_zone_inner(cols, detail, zone, seed, floor, false)
        .or_bad_request("当前原包无法匹配萨卡兹楼层首领")
}
