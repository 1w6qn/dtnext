//! 界园层结构依据 PRTS「区域」，关卡 ID 和区域变体依据国服 2.7.91 内容包。
use super::*;

const CAMP: i64 = 524_288;

#[derive(Default)]
pub(crate) struct Rogue5FloorOptions {
    pub winding_paths: bool,
    pub merchant_paths: bool,
    pub expanded: bool,
    pub long_box: bool,
    pub zone_replacements: Vec<(String, String)>,
    pub expedition: bool,
    pub duel: bool,
}

pub(super) fn generate(
    cols: &ColumnMaps,
    detail: &Record<'_>,
    zone: i64,
    seed: u64,
    rules: &FloorConfig,
    options: Rogue5FloorOptions,
) -> RuleResult<Value> {
    let draws = &cols.rogue_5_node_pools;
    let mut rng = Rng::new(seed, "rogue_5|layout");
    let mut columns = match zone {
        1 => {
            let mut columns = vec![vec![BATTLE_NORMAL; 2]];
            if options.expanded {
                let events_first = rng.chance(0.5);
                let event_minimum = if events_first { 1 } else { 2 };
                let events = column(&mut rng, rules, event_minimum, 3, &draws["SIDE_EVENT"]);
                let paths = vec![BATTLE_NORMAL; 1 + rng.below(3)];
                if events_first {
                    columns.extend([events, paths]);
                } else {
                    columns.extend([paths, events]);
                }
            } else {
                let mut middle = vec![BATTLE_NORMAL];
                middle.extend(column(&mut rng, rules, 1, 2, &draws["SIDE_EVENT"]));
                columns.push(middle);
            }
            columns.extend([vec![BATTLE_SHOP; 1 + rng.below(3)], vec![PORTAL]]);
            columns
        }
        2 => {
            let mut columns = vec![vec![CAMP; 2]];
            columns.extend(
                (0..(2 + usize::from(options.expanded)))
                    .map(|_| column(&mut rng, rules, 2, 4, &draws["INTERIOR"])),
            );
            columns.push(vec![WISH; 2]);
            columns
        }
        3..=5 => {
            let mut columns = vec![column(&mut rng, rules, 2, 3, &draws["ENTRANCE"])];
            columns.extend((0..3).map(|_| column(&mut rng, rules, 2, 4, &draws["INTERIOR"])));
            if options.duel && zone < 5 {
                columns[1][1] = DUEL;
            }
            if (zone == 4 && options.expedition) || (zone == 5 && options.long_box) {
                columns[3][1] = EXPEDITION;
            }
            match zone {
                3 => columns.push(vec![BATTLE_BOSS]),
                4 => columns.push(vec![PORTAL; 2]),
                _ => {
                    columns[3][0] = CAMP;
                    columns.extend([vec![STORY; 1 + rng.below(4)], vec![BATTLE_BOSS]]);
                }
            }
            columns
        }
        6 => {
            let entrance = if options.expanded {
                vec![CAMP; 1 + rng.below(2)]
            } else {
                vec![INCIDENT, SACRIFICE]
            };
            let preparation = if options.expanded {
                vec![BATTLE_SHOP; 1 + rng.below(2)]
            } else {
                column(&mut rng, rules, 1, 2, &draws["NON_BATTLE"])
            };
            vec![
                entrance,
                preparation,
                column(&mut rng, rules, 1, 2, &draws["BATTLE"]),
                vec![STORY; 1 + rng.below(2)],
                vec![BATTLE_BOSS],
            ]
        }
        7 => vec![
            vec![CAMP],
            column(&mut rng, rules, 1, 1, &draws["BATTLE"]),
            vec![PORTAL],
            vec![BATTLE_SHOP],
            vec![STORY],
            vec![BATTLE_BOSS],
        ],
        8 => vec![vec![STORY], vec![BATTLE_BOSS]],
        _ => return Err(RuleError::internal("界园区域编号无效")),
    };
    // 常规层入口保留至少一个可直接进入的普通作战。
    if (3..=5).contains(&zone) && !columns[0].contains(&BATTLE_NORMAL) {
        columns[0][0] = BATTLE_NORMAL;
    }
    let mut grid = Grid::new(seed, zone, columns.iter().map(Vec::len).collect());
    let normal = battle_pool(detail, zone, "n");
    let elite = battle_pool(detail, zone, "e");
    let boss = match zone {
        3 => pick_stage(&mut rng, &bosses::middle(detail, "rogue_5", true)),
        5..=8 => bosses::ending(cols, detail, "rogue_5", &zone.to_string(), "").and_then(|v| v.into_iter().next()),
        _ => None,
    };
    let mut normal_left = normal.clone();
    let mut elite_left = elite.clone();
    let last = columns.len() - 1;
    for (x, choices) in columns.into_iter().enumerate() {
        for (y, kind) in choices.into_iter().enumerate() {
            grid.set_type(x, y, kind);
            let stage = match kind {
                BATTLE_SHOP => super::shop_stage(cols, detail, "rogue_5", zone),
                BATTLE_NORMAL => Some(draw_stage(&normal, &mut normal_left, &mut rng)?),
                BATTLE_ELITE => Some(draw_stage(&elite, &mut elite_left, &mut rng)?),
                BATTLE_BOSS => Some(
                    boss.clone().or_internal("界园区域缺少险路恶敌")?,
                ),
                _ => None,
            };
            if let Some(stage) = stage {
                grid.set_stage(x, y, stage);
            }
            if x == last {
                grid.set_zone_end(x, y);
            }
        }
    }
    grid.build_edges(cols, false, Vertical::None, rules);
    if options.winding_paths || options.merchant_paths {
        for x in 0..last {
            for y in 1..grid.columns[x].len() {
                if grid.columns[x][y - 1..=y].iter().any(|node| {
                    let kind = node.kind;
                    (options.winding_paths && x > 0 && matches!(kind, CAMP | PORTAL))
                        || (options.merchant_paths && kind == BATTLE_SHOP)
                }) {
                    grid.add_edge(x, y - 1, x, y, true);
                    grid.add_edge(x, y, x, y - 1, true);
                }
            }
        }
    }
    let base_id = format!("zone_{zone}");
    let mut replacements = options.zone_replacements.iter().filter_map(|(from, to)| {
        (from == &base_id && detail.dict_record("Zones", to).is_some()).then_some(to.as_str())
    });
    let replacement = replacements.next().filter(|target| replacements.all(|other| other == *target));
    let zone_id = if let Some(id) = replacement {
        id.to_owned()
    } else if options.expanded && matches!(zone, 1 | 2 | 6) {
        format!("{base_id}_b")
    } else {
        base_id
    };
    detail.dict_record("Zones", &zone_id).or_bad_request("当前原包缺少界园区域")?;
    Ok(grid.into_zone_with_id(&zone_id))
}

pub(in crate::rlv2) fn battle_pool(detail: &Record<'_>, zone: i64, difficulty: &str) -> Vec<String> {
    let first_zone = if matches!(zone, 6 | 7) { 6 } else { zone };
    let mut pool = stage_pool(detail, &format!("ro5_{difficulty}_{first_zone}_"));
    if first_zone == 6 {
        pool.extend(stage_pool(detail, &format!("ro5_{difficulty}_7_")));
    }
    pool
}

fn column(
    rng: &mut Rng,
    rules: &FloorConfig,
    min: usize,
    max: usize,
    pool: &[(i64, i64)],
) -> Vec<i64> {
    (0..min + rng.below(max - min + 1))
        .map(|_| pick_weighted(rng, pool, rules))
        .collect()
}

fn draw_stage(pool: &[String], unused: &mut Vec<String>, rng: &mut Rng) -> RuleResult<String> {
    RuleError::internal_if(pool.is_empty(), "界园区域关卡池为空")?;
    if unused.is_empty() {
        unused.extend_from_slice(pool);
    }
    Ok(unused.remove(rng.below(unused.len())))
}

pub(in crate::rlv2) fn generate_run_zone(
    pkg: &Package, theme: &str, zone: i64, seed: u64, config: Option<&RunMapConfig>, options: Rogue5FloorOptions,
) -> RuleResult<(Value, Option<Value>)> {
    with_main_floor(pkg, theme, zone, seed, config, |detail, seed, rules, _| {
        Ok((generate(&crate::rlv2::catalog::loaded(pkg)?.columns, detail, zone, seed, rules, options)?, None))
    })
}

pub(super) fn override_stage_candidates(detail: &Record<'_>, zone: i64, kind: PoolKind, prefix: &str) -> StageCandidates {
    if kind == PoolKind::StageBoss {
        StageCandidates::AlreadyBound
    } else if matches!(zone, 6 | 7) {
        StageCandidates::Actual(battle_pool(detail, zone, prefix))
    } else {
        StageCandidates::Standard
    }
}
