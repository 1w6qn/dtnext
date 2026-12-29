use super::*;

pub(crate) fn candidates(pkg: &Package, filter: impl Fn(Kind) -> bool) -> Vec<String> {
    let list = some_or!(module_definition(pkg).and_then(|module| module.list("ScrapItemToType")), return Vec::new());
    (0..list.len())
        .filter_map(|i| {
            let row = list.table(i)?;
            let id = row.nonempty_str("Key")?;
            filter(kind_from_entry(row)?).then(|| id.to_owned())
        })
        .filter(|id| {
            kind(pkg, id) != Some(Kind::Move) || move_definition(pkg, id).is_some()
        })
        .collect()
}

// PRTS《引擎配件目录》标注了各来源的候选，实际可用性仍以本版 Scrap 模块为准。
pub(crate) fn shop_candidates(pkg: &Package) -> Vec<String> {
    candidates(pkg, |_| true).into_iter()
        .filter(|id| !matches!(id.as_str(),
            "rogue_6_scrap_M_11" | "rogue_6_scrap_M_12" | "rogue_6_scrap_G_08" |
            "rogue_6_scrap_G_09" | "rogue_6_scrap_G_10" | "rogue_6_scrap_G_11" |
            "rogue_6_scrap_G_12" | "rogue_6_scrap_G_16" | "rogue_6_scrap_G_18"
        ))
        .collect()
}

pub(super) fn cultivated(id: &str) -> bool {
    matches!(id,
        "rogue_6_scrap_G_03" | "rogue_6_scrap_G_04" | "rogue_6_scrap_G_05" |
        "rogue_6_scrap_G_06" | "rogue_6_scrap_G_09" | "rogue_6_scrap_G_10" |
        "rogue_6_scrap_G_16" | "rogue_6_scrap_G_17" | "rogue_6_scrap_G_18" |
        "rogue_6_scrap_M_04" | "rogue_6_scrap_M_07" | "rogue_6_scrap_M_08" |
        "rogue_6_scrap_M_09" | "rogue_6_scrap_M_10" | "rogue_6_scrap_M_11" |
        "rogue_6_scrap_M_12" | "rogue_6_scrap_M_13" | "rogue_6_scrap_M_14" |
        "rogue_6_scrap_M_16"
    )
}

pub(in super::super) fn ordinary_drop(id: &str) -> bool {
    !matches!(id, "rogue_6_scrap_G_08" | "rogue_6_scrap_G_11" | "rogue_6_scrap_G_12" | "rogue_6_scrap_G_16")
}

pub(crate) fn random_id(
    pkg: &Package,
    filter: impl Fn(Kind) -> bool,
    seed: u64,
) -> Option<String> {
    let mut ids = candidates(pkg, filter);
    ids.retain(|id| ordinary_drop(id));
    let mut rng = SeededRng::new(seed);
    ids.get(rng_below(&mut rng, ids.len())).cloned()
}

pub(crate) fn initialise(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    _detail: &Record<'_>,
    mode: &str,
    grade: i64,
    now: i64,
) -> RuleResult {
    let seed = seed_id(pkg).or_internal("缺少黑流树海种子配置")?;
    let capacity_delta = crate::difficulty_effects::at(pkg,THEME,mode,grade).count("scrap.capacity");
    adjust_limit(current, capacity_delta)?;
    let unlocked = crate::development::run_nodes(state, THEME);
    let bonus = native_growth::amount(pkg, THEME, unlocked.as_ref(), Growth::SeedAtStart, None);
    let base = crate::training_effects::opening_count(pkg,current,"initial_scrap_seed_count")?;
    let count = base.checked_add(bonus).and_then(|n|u16::try_from(n).ok())
        .or_bad_request("黑流开局种子数量超过可枚举的实例范围")?;
    for _ in 0..count {
        gain(state, pkg, current, seed, now)?;
    }
    Ok(())
}
