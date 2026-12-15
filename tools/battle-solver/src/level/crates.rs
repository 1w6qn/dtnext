use super::*;

const CRATE: &str = "trap_001_crate";

pub struct CrateLayout {
    pub level: Value,
    pub cells: Vec<Cell>,
    pub cost: i32,
    pub redeploy: f64,
}

fn tile_index(map: &Value, pos: Cell) -> usize {
    let rows = map["map"].as_array().unwrap();
    rows[rows.len() - 1 - pos.row as usize][pos.col as usize]
        .as_u64()
        .unwrap() as usize
}

fn with_crates(level: &Value, cells: &[Cell]) -> Value {
    let mut result = level.clone();
    // 搜索只使用已经布好的障碍，不再从手牌追加装置。
    result["predefines"]["tokenCards"] = Value::Array(Vec::new());
    let map = &mut result["mapData"];
    for &pos in cells {
        // 同一地形定义可能被多格引用。单独复制，保留飞行通行权。
        let mut tile = map["tiles"][tile_index(map, pos)].clone();
        tile["passableMask"] = (motion_mask(&tile["passableMask"]).unwrap() & !1).into();
        tile["buildableType"] = 0.into();
        let tiles = map["tiles"].as_array_mut().unwrap();
        let index = tiles.len();
        tiles.push(tile);
        let rows = map["map"].as_array_mut().unwrap();
        let row = rows.len() - 1 - pos.row as usize;
        rows[row][pos.col as usize] = index.into();
    }
    result
}

pub fn crate_variants(pkg: &Package, level: &Value, difficulty: u64) -> Result<Vec<CrateLayout>> {
    let [card] = array(&level["predefines"]["tokenCards"])? else {
        return Ok(Vec::new());
    };
    if card["inst"]["characterKey"] != CRATE || card["hidden"] == true || card["hidden"] == 1 {
        return Ok(Vec::new());
    }
    let count = integer(card, "initialCnt", 0)?.clamp(0, 2);
    if count == 0 || integer(&card["inst"], "level", 1)? != 1 {
        return Ok(Vec::new());
    }
    let trap = pkg
        .record("character_table", "Characters", CRATE)
        .context("内容包缺少障碍物")?;
    let phase = usize::try_from(integer(&card["inst"], "phase", 0)?)?;
    let stats = trap
        .list("Phases")
        .and_then(|phases| phases.table(phase))
        .and_then(|phase| phase.list("AttributesKeyFrames"))
        .and_then(|frames| frames.table(0))
        .and_then(|frame| frame.table("Data"))
        .context("障碍物缺少初始属性")?;
    let stat = |key: &str| {
        stats
            .i64(key)
            .map(|v| v as f64)
            .or_else(|| stats.f32(key).map(f64::from))
            .filter(|v| v.is_finite() && *v >= 0.0)
            .with_context(|| format!("障碍物缺少有效的 {key}"))
    };
    let mut warnings = BTreeSet::new();
    let mut occupied = unavailable_tiles(level, LevelUse::StaticBattle, &mut warnings, None)?;
    let Some(cost) =
        runes::crate_rules(level, difficulty, CRATE, trap, stat("Cost")?, &mut occupied)?
    else {
        return Ok(Vec::new());
    };
    let redeploy = stat("RespawnTime")?;
    let map = &level["mapData"];
    let mut grid = Grid::load(map, &occupied, &mut warnings)?;
    let mut routes = Vec::<(&Value, usize)>::new();
    // PRTS《障碍物》2026-11-01：连未必出兵的地面路线也不能封死。
    for raw in array(&level["routes"])? {
        if enum_name(&raw["motionMode"], &["WALK", "FLY", "E_NUM"])? != "WALK" {
            continue;
        }
        if let Some((_, weight)) = routes.iter_mut().find(|(route, _)| *route == raw) {
            *weight += 1;
        } else {
            routes.push((raw, 1));
        }
    }
    let measure = |grid: &Grid| -> Result<f64> {
        let mut distance = 0.0;
        for &(raw, weight) in &routes {
            let route = load_route(
                raw,
                grid,
                false,
                LevelUse::StaticBattle,
                &mut BTreeSet::new(),
            )?;
            distance += RouteTiming::new(&route).distance * weight as f64;
        }
        Ok(distance)
    };
    let baseline = match measure(&grid) {
        Ok(distance) => distance,
        Err(error) if error.is::<NativeOnly>() => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut recommended = BTreeSet::new();
    let mut sites = Vec::new();
    for &(pos, kind) in &grid.tiles {
        let index = grid.index(pos).unwrap();
        if kind.accepts(Placement::Melee) && grid.passable[index] & 1 != 0 {
            sites.push(pos);
            if map["tiles"][tile_index(map, pos)]["tileKey"] == "tile_rcm_crate" {
                recommended.insert(pos);
            }
        }
    }
    let original = grid.passable.clone();
    let mut beam = vec![Vec::<Cell>::new()];
    let mut result = Vec::new();
    for depth in 0..count {
        let mut seen = BTreeSet::new();
        let mut next = Vec::new();
        for prefix in &beam {
            for &pos in &sites {
                if prefix.contains(&pos) {
                    continue;
                }
                let mut cells = prefix.clone();
                cells.push(pos);
                if !seen.insert(cells.iter().copied().collect::<BTreeSet<_>>()) {
                    continue;
                }
                grid.passable.clone_from(&original);
                for &cell in &cells {
                    let index = grid.index(cell).unwrap();
                    grid.passable[index] &= !1;
                }
                let distance = match measure(&grid) {
                    Ok(value) => value,
                    Err(error) if error.is::<NativeOnly>() => continue,
                    Err(error) => return Err(error),
                };
                let hints = cells.iter().filter(|p| recommended.contains(*p)).count();
                next.push((cells, distance, hints));
            }
        }
        next.sort_by(|a, b| {
            b.2.cmp(&a.2)
                .then_with(|| b.1.total_cmp(&a.1))
                .then(a.0.cmp(&b.0))
        });
        // 多条等长岔路需同时放箱才能绕远，保留尚未增加路程的中间布局。
        beam = next.iter().take(4).map(|item| item.0.clone()).collect();
        let quota = if depth == 0 { 2 } else { 4 };
        for (cells, _, _) in next
            .into_iter()
            .filter(|v| v.1 > baseline + 1e-6)
            .take(quota)
        {
            result.push(CrateLayout {
                level: with_crates(level, &cells),
                cells,
                cost,
                redeploy,
            });
        }
    }
    Ok(result)
}
