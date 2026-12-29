use super::bag::copper_rules;
use super::*;

pub(super) fn gain_floor_wrath(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    floor: i64,
) -> RuleResult {
    let difficulty = difficulty_effects::current(pkg,current);
    let wrath_count = current["module"]["wrath"]["wraths"].as_array()
        .map_or(0, Vec::len);
    current["module"]["wrath"]["newWrath"] = json!(-1);
    let floors = copper_rules(pkg).and_then(|v|v["wrathFloors"].get(usize::from(difficulty.enabled("wrath.strong"))))
        .and_then(Value::as_array);
    if !floors.is_some_and(|values|wrath_count < values.len() && values.iter().any(|f|f.as_i64()==Some(floor))) {
        return Ok(());
    }
    let module = some_or!(document(pkg, "Wrath"), return Ok(()));
    let rows = records(&module, "WrathData");
    let hidden = module
        .table("ModuleConsts")
        .and_then(|row| row.str("HiddenWrathType"));
    let active: BTreeSet<_> = current["module"]["wrath"]["wraths"].array_items()
        .filter_map(|item| item.as_str().and_then(|id| rows.get(id))?.str("Group"))
        .collect();
    let level = difficulty.count("wrath.phase");
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for (id, row) in rows {
        if row.i64("Level") != Some(level) || row.bool("IsPacified") == Some(true) {
            continue;
        }
        if let Some(group) = row
            .str("Group")
            .filter(|group| Some(*group) != hidden && !active.contains(group))
        {
            groups.entry(group).or_default().push(id);
        }
    }
    let mut rng = SeededRng::new(random::keyed(state, current, THEME, &format!("wrath|{floor}")));
    if let Some(entries) = groups.values().nth(rng_below(&mut rng, groups.len())) {
        gain_wrath(
            state,
            pkg,
            current,
            entries[rng_below(&mut rng, entries.len())],
        )?;
    }
    Ok(())
}

pub(crate) fn gain_wrath(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    id: &str,
) -> RuleResult {
    let module = some_or!(document(pkg, "Wrath"), return Ok(()));
    let rows = records(&module, "WrathData");
    let row = some_or!(rows.get(id), return Ok(()));
    let active = current["module"]["wrath"]["wraths"].as_array_mut().or_internal("岁时状态缺失")?;
    if let Some(index) = active.iter().position(|value| {
        value
            .as_str()
            .and_then(|id| rows.get(id))
            .is_some_and(|old| old.str("Group") == row.str("Group"))
    }) {
        if !row.require_bool("IsPacified")? {
            return Ok(());
        }
        active[index] = json!(id);
        current["module"]["wrath"]["newWrath"] = json!(index);
    } else {
        active.push(json!(id));
        let index = active.len() - 1;
        current["module"]["wrath"]["newWrath"] = json!(index);
    }
    let archive_id = if id.starts_with("rogue_5_wrath_1_") {
        id.split('_').take(5).collect::<Vec<_>>().join("_")
    } else {
        id.to_owned()
    };
    crate::settle::note_discovery(state, "wrath", &archive_id)
}

pub(crate) fn pacify(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
) -> RuleResult {
    let module = some_or!(document(pkg, "Wrath"), return Ok(()));
    let rows = records(&module, "WrathData");
    let group = current["module"]["wrath"]["wraths"].array_items()
        .filter_map(|v| rows.get(v.as_str()?))
        .find(|row| row.bool("IsPacified") == Some(false))
        .and_then(|row| row.str("Group"));
    if let Some((id, _)) = rows.iter().find(|(_, row)| {
        group.is_some() && row.str("Group") == group && row.bool("IsPacified") == Some(true)
    }) {
        gain_wrath(state, pkg, current, id)?;
    }
    Ok(())
}
