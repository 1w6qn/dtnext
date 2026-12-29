use super::*;

pub(super) fn opening(cols: &ColumnMaps, detail: &Record<'_>, seed: u64, rules: &FloorConfig) -> Grid {
    let mut rng = Rng::new(seed, "map|y_size|rogue_2|1|2");
    let x2 = if rng.chance(0.5) { 3 } else { 1 };
    let mut grid = Grid::new(seed, 1, vec![1, 2, x2, 2, 1]);
    if x2 == 3 {
        grid.variation = vec![
            String::from("rogue_2_variation_5"),
            String::from("rogue_2_variation_3"),
        ];
    }
    let normal = stage_pool(detail, "ro2_n_1_");
    let mut rng = Rng::new(seed, "map|normal_stage|rogue_2|1|0|0");
    grid.set_type(0, 0, BATTLE_NORMAL);
    if let Some(stage) = pick_stage(&mut rng, &normal) {
        grid.set_stage(0, 0, stage);
    }
    let mut shop_used = false;
    for x in 1..=3 {
        for y in 0..grid.columns[x].len() {
            let mut rng = Rng::new(seed, &format!("map|node_type|rogue_2|1|{x}|{y}"));
            let table = column_weights(cols, "rogue_2", 1);
            let ty = if shop_used {
                let without_shop: Vec<_> = table.iter().copied().filter(|&(kind, _)| kind != BATTLE_SHOP).collect();
                pick_weighted(&mut rng, &without_shop, rules)
            } else {
                pick_weighted(&mut rng, table, rules)
            };
            if ty == BATTLE_SHOP {
                shop_used = true;
            }
            grid.set_type(x, y, ty);
            if ty == BATTLE_SHOP {
                assign_shop_stage(cols, &mut grid, detail, "rogue_2", 1, x, y);
            }
        }
    }
    grid.set_type(4, 0, BATTLE_SHOP);
    assign_shop_stage(cols, &mut grid, detail, "rogue_2", 1, 4, 0);
    grid.set_zone_end(4, 0);
    grid.build_edges(cols, false, Vertical::ChanceFrom(0, percent(cols.edge_percent.rogue_2_vertical)), rules);
    if !grid.variation.is_empty() {
        let mut rng = Rng::new(seed, "map|variation_edge|rogue_2|1");
        let ty = rng.below(grid.columns[1].len());
        grid.add_edge(0, 0, 1, ty, true);
        // 覆盖边密度时，幻觉的锁路不能吃掉入口最后一条免费出边。
        if rules.forward_edge_percent.is_some() && grid.columns[0][0].next.iter().all(|edge| edge.2) {
            grid.add_edge(0, 0, 1, 1 - ty, false);
        }
    }
    grid
}

fn grid_rogue_2_zone(
    cols: &ColumnMaps,
    detail: &Record<'_>, zone: i64, seed: u64, rules: &FloorConfig,
    bonus_columns: usize, locked_kinds: &[i64],
) -> Grid {
    if zone == 6 {
        let mut grid = Grid::new(seed, 6, vec![1, 1, 1, 1]);
        for (x, node) in [BATTLE_SHOP, REST, BATTLE_NORMAL, BATTLE_BOSS].into_iter().enumerate() {
            grid.set_type(x, 0, node);
        }
        assign_shop_stage(cols, &mut grid, detail, "rogue_2", zone, 0, 0);
        assign_battle_stage(&mut grid, detail, "rogue_2", zone, seed, 2, 0, BATTLE_NORMAL);
        fill_tail(cols, &mut grid, detail, "rogue_2", zone, &[BATTLE_BOSS]);
        grid.build_edges(cols, false, Vertical::None, rules);
        return grid;
    }
    let (columns, max_branch, tail) = cols.draw_floor("rogue_2", zone);
    let (columns, max_branch) = (*columns, *max_branch);
    let mut heights = zone_heights(seed, "rogue_2", zone, columns - 1, max_branch, rules);
    heights.extend((0..bonus_columns).map(|position| 1 + Rng::new(seed, &format!("map|echo|{zone}|{position}")).below(max_branch)));
    let weights = column_weights(cols, "rogue_2", zone).iter().copied()
        .filter(|(kind, _)| !locked_kinds.contains(kind)).collect::<Vec<_>>();
    ColumnDraw {cols,theme:"rogue_2",detail,zone,seed,rules}.build_with_weights(
        heights, tail, Vertical::ChanceFrom(1, percent(cols.edge_percent.rogue_2_vertical)),
        &weights, |_| {},
    )
}

/// 官服抓包中第二层末有两处得偿所愿，第四层末另有一处诡意行商。
pub(in crate::rlv2) fn generate_rogue_2_run_zone(
    cols: &ColumnMaps,
    detail: &Record<'_>, zone: i64, seed: u64, config: Option<&RunMapConfig>,
    variations: Vec<String>, locked_kinds: &[i64],
) -> Value {
    let default = FloorConfig::default();
    let rules = config.and_then(|config| config.floor(zone)).unwrap_or(&default);
    let seed = map_seed(seed, &format!("map|zone|rogue_2|{zone}"));
    let mut changed_width = variations.iter().filter_map(|id| {
        let description = detail.dict_record("VariationData", id)?.str("FunctionDesc")?;
        let (width, _) = description.strip_prefix("本层+")?.split_once("节点长度")?;
        width.parse::<u16>().ok().map(usize::from)
    });
    // This wording defines an extra column count, not a new topology or a roll weight.
    let bonus_columns = changed_width.next().filter(|_| changed_width.next().is_none()).unwrap_or(0);
    let mut grid = grid_rogue_2_zone(cols, detail, zone, seed, rules, bonus_columns, locked_kinds);
    grid.variation = variations;
    grid.into_zone()
}

pub(in crate::rlv2) fn generate_rogue_2_hidden_zone(
    cols: &ColumnMaps, detail: &Record<'_>, seed: u64,
) -> Option<(Value, Value)> {
    if !registered_portal(detail, "zone_7") {
        return None;
    }
    // 抓包 610、700 同一局为 2/2/1/1，首列有一条斜边。列高分布未见原包权重。
    let final_battles = 1 + Rng::new(seed, "map|hidden_width|rogue_2|7").below(2);
    let mut grid = Grid::new(seed, 7, vec![2, 2, final_battles, 1]);
    for y in 0..2 {
        grid.set_type(0, y, WISH);
    }
    let rules = FloorConfig::default();
    let battles: Vec<_> = column_weights(cols, "rogue_2", 7).iter().copied()
        .filter(|(kind, _)| matches!(*kind, BATTLE_NORMAL | BATTLE_ELITE)).collect();
    for x in 1..=2 {
        for y in 0..grid.columns[x].len() {
            let kind = if final_battles == 1 {
                if (x, y) == (1, 0) { BATTLE_NORMAL } else { BATTLE_ELITE }
            } else {
                let mut rng = Rng::new(seed, &format!("map|hidden_kind|{x}|{y}"));
                pick_weighted(&mut rng, &battles, &rules)
            };
            let prefix = match kind {
                BATTLE_NORMAL => "n",
                BATTLE_ELITE => "e",
                _ => return None,
            };
            let mut rng = Rng::new(seed, &format!("map|hidden_battle|{x}|{y}"));
            let floor = 5 + rng.below(2);
            let stages = stage_pool(detail, &format!("ro2_{prefix}_{floor}_"));
            grid.set_type(x, y, kind);
            grid.set_stage(x, y, pick_stage(&mut rng, &stages)?);
        }
    }
    let mut rng = Rng::new(seed, "map|hidden_boss");
    let bosses = ["ro2_b_8", "ro2_b_9", "ro2_b_10"].into_iter()
        .filter_map(|stage| first_stage(detail, stage))
        .collect::<Vec<_>>();
    grid.set_type(3, 0, BATTLE_BOSS);
    grid.set_stage(3, 0, pick_stage(&mut rng, &bosses)?);
    grid.set_zone_end(3, 0);
    grid.build_edges(cols, false, Vertical::None, &rules);
    // 610、614 已公开节点类型与首领关卡，两列战斗关卡分别在 620、638 才公开。
    let mut truth = grid.truth();
    truth["stagesOnExit"] = json!(true);
    for node in grid.columns.iter_mut().flatten() {
        if matches!(node.kind, BATTLE_NORMAL | BATTLE_ELITE) {
            node.stage = None;
        }
    }
    Some((grid.into_zone(), truth))
}

pub(super) fn draw(cols: &ColumnMaps, detail: &Record<'_>, zone: i64, seed: u64, floor: &FloorConfig) -> RuleResult<Grid> {
    Ok(grid_rogue_2_zone(cols, detail, zone, seed, floor, 0, &[]))
}
