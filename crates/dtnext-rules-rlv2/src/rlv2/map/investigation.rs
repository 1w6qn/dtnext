//! PRTS 国服《探索者的银凇止境/深入调查》（2026-12）给出固定路线与变化方向。
//! 未公布的权重按战斗翻倍、紧急三倍估算，跨层关卡按四分之一估算。
use super::*;

#[derive(Clone, Copy)]
enum Slot {
    Fixed(i64),
    Combat,
    Event,
    Any,
}

fn route(id: u8, floor: i64) -> Option<&'static [Slot]> {
    use Slot::{Combat, Event, Fixed as F};
    Some(match (id, floor) {
        (4, 1) => &[F(BATTLE_NORMAL), F(REST), F(BATTLE_SHOP)],
        (4, 2) => &[F(BATTLE_NORMAL), F(PORTAL), F(WISH)],
        (4, 3 | 5) => &[F(BATTLE_NORMAL), F(PORTAL), F(PORTAL), F(BATTLE_BOSS)],
        (4, 4) => &[F(BATTLE_NORMAL), F(BATTLE_SHOP), F(PORTAL), F(WISH)],
        (6, 1 | 3) => &[F(REST), F(REST), F(BATTLE_SHOP)],
        (6, 2 | 4) => &[F(BATTLE_NORMAL); 3],
        (6, 5) => &[F(BATTLE_SHOP), F(REST), F(BATTLE_BOSS)],
        (13, 1) => &[F(BATTLE_NORMAL), F(REST), F(WISH)],
        (13, 2) => &[Combat, Event, F(WISH)],
        (13, 3) => &[Combat, Event, Event, F(BATTLE_SHOP)],
        (13, 4) => &[Combat, Event, Event, F(WISH)],
        _ => return None,
    })
}

fn columns(id: u8, floor: i64, seed: u64, rules: &FloorConfig) -> Vec<(Slot, usize)> {
    if let Some(route) = route(id, floor) {
        return route.iter().map(|&slot| (slot, 1)).collect();
    }
    let mut heights = match floor {
        1 => sami_opening_heights(seed),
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

fn draw(slot: Slot, id: u8, floor: i64, rng: &mut Rng, rules: &FloorConfig) -> i64 {
    if let Slot::Fixed(ty) = slot {
        return ty;
    }
    let mut weights = Vec::new();
    for &(ty, mut weight) in column_weights("rogue_3", floor) {
        let combat = matches!(ty, BATTLE_NORMAL | BATTLE_ELITE);
        if matches!(ty, UNKNOWN | STORY_HIDDEN)
            || (id == 3 && ty == BATTLE_SHOP)
            || (combat && matches!(slot, Slot::Event))
            || (!combat && matches!(slot, Slot::Combat))
        {
            continue;
        }
        if id == 2 && combat {
            weight *= 2;
        } else if matches!(id, 5 | 9) && ty == BATTLE_ELITE {
            weight *= 3;
        }
        weights.push((ty, weight));
    }
    pick_weighted(rng, &weights, rules)
}

pub(in crate::rlv2) fn generate_investigation(
    detail: &Record<'_>,
    id: u8,
    floor: i64,
    seed: u64,
    config: Option<&RunMapConfig>,
    pools: Option<&RunPoolConfig>,
) -> Result<(Value, Option<Value>), RuleError> {
    if !(1..=5).contains(&floor) {
        return Err(RuleError::bad_request("深入调查层号无效"));
    }
    let default = FloorConfig::default();
    let rules = config.and_then(|c| c.floor(floor)).unwrap_or(&default);
    let seed = fnv1a(seed, &format!("map|investigation|{id}|{floor}"));
    let layout = columns(id, floor, seed, rules);
    let heights = layout.iter().map(|&(_, height)| height).collect();
    let mut grid = Grid::new(seed, &floor.to_string(), floor, floor, heights, None);
    for (x, &(slot, height)) in layout.iter().enumerate() {
        for y in 0..height {
            let key = format!("investigation|{x}|{y}");
            let mut rng = Rng::new(seed, &key);
            let ty = draw(slot, id, floor, &mut rng, rules);
            grid.set_type(x, y, ty);
            if ty == BATTLE_SHOP {
                assign_shop_stage(&mut grid, detail, "rogue_3", floor, x, y);
            } else if id == 6 && ty == BATTLE_NORMAL {
                // 护卫者仍计作普通节点，只有关卡和熟练度使用首领规则。
                grid.set_stage(x, y, format!("ro3_b_{}", 1 + rng.below(3)));
            } else if matches!(ty, BATTLE_NORMAL | BATTLE_ELITE) {
                let source = if id == 8 && rng.chance(0.25) {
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
                .ok_or_else(|| RuleError::internal("深入调查作战池为空"))?;
                grid.set_stage(x, y, stage);
            }
            if x + 1 == layout.len() {
                grid.set_zone_end(x, y);
            }
            if x == 0 {
                grid.set_visibility(x, y, 0);
            } else {
                grid.mask_node(x, y, hidden_kind_of(ty));
            }
        }
    }
    let vertical = match id {
        7 => Vertical::None,
        10 => Vertical::ChanceFrom(1, 0.5),
        _ => Vertical::From(1),
    };
    grid.build_edges(false, vertical, rules);
    let truth = grid.truth();
    Ok((grid.into_zone(), Some(truth)))
}
