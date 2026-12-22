//! Custom Sami investigation layouts, kept separate from the selected package's stage list.
use super::*;

#[derive(Clone, Copy)]
enum Slot {
    Fixed(i64),
    Combat,
    Event,
    Any,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Routes {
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

fn routes() -> Option<&'static Routes> {
    static DATA: std::sync::LazyLock<Option<Routes>> = std::sync::LazyLock::new(|| {
        let r: Routes = serde::Deserialize::deserialize(crate::rlv2::catalog::table("rogue_3.investigationMap")).ok()?;
        (r.scope == "explicit-custom-layouts" && (1..=10000).contains(&r.combat_multiplier)
            && (1..=10000).contains(&r.elite_multiplier) && r.other_floor_percent <= 100
            && r.routes.values().flat_map(|floors| floors.values()).all(|l| !l.is_empty())).then_some(r)
    });
    DATA.as_ref()
}

pub(super) fn validate_catalog() -> RuleResult {
    RuleError::internal_if(routes().is_none(), "萨米自定义调查路线配置无效")
}

fn columns(routes: &Routes, id: u8, floor: i64, seed: u64, rules: &FloorConfig) -> Vec<(Slot, usize)> {
    if let Some(route) = routes.routes.get(&id).and_then(|by_floor| by_floor.get(&floor)) {
        return route.iter().map(|&slot| (slot, 1)).collect();
    }
    let mut heights = match floor {
        1 => rogue_3::opening_heights(seed),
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

fn draw(routes: &Routes, slot: Slot, id: u8, floor: i64, rng: &mut Rng, rules: &FloorConfig) -> i64 {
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
            weight *= routes.combat_multiplier;
        } else if matches!(id, 5 | 9) && ty == BATTLE_ELITE {
            weight *= routes.elite_multiplier;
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
) -> RuleResult<(Value, Option<Value>)> {
    RuleError::reject_if(!(1..=5).contains(&floor), "深入调查层号无效")?;
    let default = FloorConfig::default();
    let rules = config.and_then(|c| c.floor(floor)).unwrap_or(&default);
    let seed = fnv1a(seed, &format!("map|investigation|{id}|{floor}"));
    let routes = routes().or_internal("萨米自定义调查路线配置无效")?;
    let layout = columns(routes, id, floor, seed, rules);
    let heights = layout.iter().map(|&(_, height)| height).collect();
    let mut grid = Grid::new(seed, floor, heights);
    for (x, &(slot, height)) in layout.iter().enumerate() {
        for y in 0..height {
            let key = format!("investigation|{x}|{y}");
            let mut rng = Rng::new(seed, &key);
            let ty = draw(routes, slot, id, floor, &mut rng, rules);
            grid.set_type(x, y, ty);
            if ty == BATTLE_SHOP {
                assign_shop_stage(&mut grid, detail, "rogue_3", floor, x, y);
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
    grid.build_edges(false, vertical, rules);
    let truth = grid.truth();
    Ok((grid.into_zone(), Some(truth)))
}
