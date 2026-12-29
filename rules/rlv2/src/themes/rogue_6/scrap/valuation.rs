use super::*;

pub(super) fn add_value(item: &mut Value, delta: i64) {
    let mut value = item.field_i64("value").unwrap_or(0).saturating_add(delta).max(0);
    if item.field_str("id") == Some("rogue_6_scrap_G_05") {
        value = value.min(999);
    }
    item["value"] = json!(value);
}

pub(in super::super) fn on_nodes_revealed(current: &mut Value, count: i64) -> RuleResult {
    if count == 0 {
        return Ok(());
    }
    if let Some(items) = inventory_mut(current)? {
        for item in items.values_mut().filter(|item| item.field_str("id") == Some("rogue_6_scrap_G_03")) {
            add_value(item, count);
        }
    }
    Ok(())
}

pub(crate) fn removal_delta(state: &mut PlayerState, current: &Value) -> RuleResult {
    let new = some_or!(inventory(current), return Ok(()));
    if let Some(Value::Object(old)) =
        state.get(&["rlv2", "current", "module", "scrap", "inventory"])
    {
        for id in old.keys().filter(|id| !new.contains_key(*id)) {
            state.remove_value_with_delta(&[
                "rlv2",
                "current",
                "module",
                "scrap",
                "inventory",
                id,
            ])?;
        }
    }
    let was_driving = state
        .get(&[
            "rlv2",
            "current",
            "module",
            "scrap",
            "activeVehicle",
            "instId",
        ])
        .is_some();
    if was_driving
        && current
            .pointer("/module/scrap/activeVehicle/instId")
            .is_none()
    {
        state.remove_value_with_delta(&[
            "rlv2",
            "current",
            "module",
            "scrap",
            "activeVehicle",
            "instId",
        ])?;
    }
    Ok(())
}

pub(crate) fn apply_leak_penalty(current: &Value, player: &mut Value, leaked: i64) -> (i64, i64) {
    let copies = inventory(current)
        .into_iter()
        .flat_map(|items| items.values())
        .filter(|item| item.field_str("id") == Some("rogue_6_scrap_G_17"))
        .count() as i64;
    let extra = leaked.max(0).saturating_mul(copies);
    let shield = extra.min(
        player["property"]["shield"].i64_or_zero()
            .max(0),
    );
    let hp = (extra - shield).min(
        player["property"]["hp"]["current"].i64_or_zero()
            .max(0),
    );
    if shield > 0 {
        add_property_i64(player, "shield", -shield);
    }
    if hp > 0 {
        add_hp(player, "current", -hp);
    }
    (shield, hp)
}

pub(crate) fn appreciate_natural(pkg: &Package, current: &mut Value, amount: i64) -> RuleResult {
    if amount == 0 { return Ok(()); }
    if let Some(items) = inventory_mut(current)? {
        for item in items.values_mut() {
            let natural = item.field_str("id").and_then(|id| kind(pkg, id)) == Some(Kind::Goods);
            if natural { add_value(item, amount); }
        }
    }
    Ok(())
}

pub(crate) fn on_battle(pkg: &Package, current: &mut Value, perfect: bool) -> RuleResult<Vec<Value>> {
    let crystallized = module_definition(pkg)
        .and_then(|data| data.dict_record("GoodsScrapData", "rogue_6_scrap_G_06"))
        .and_then(|row| {
            let desc = row.str("ScrapDesc")?;
            let amount = desc.strip_prefix("每次完美作战后估价+")?
                .strip_suffix("，非完美作战后自身损坏")?;
            positive_valuation(amount)
        });
    let mut destroyed = Vec::new();
    if let Some(items) = inventory_mut(current)? {
        for (inst, item) in items {
            match item.field_str("id") {
                Some("rogue_6_scrap_G_02") => add_value(item, 2),
                Some("rogue_6_scrap_G_17") => add_value(item, 6),
                Some("rogue_6_scrap_G_06") => {
                    if let Some(amount) = crystallized {
                        if perfect {
                            add_value(item, amount);
                        } else {
                            destroyed.push(inst.clone());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut pushes = Vec::new();
    for inst in destroyed {
        remove(current, &inst)?;
        pushes.push(broke("rogue_6_scrap_G_06"));
    }
    Ok(pushes)
}

pub(crate) fn on_recruit(state: &mut PlayerState) -> RuleResult {
    let mut current = match state.get(&["rlv2", "current"]) {
        Some(value) if read_scrap(&value).is_some() => value,
        _ => return Ok(()),
    };
    if let Some(items) = inventory_mut(&mut current)? {
        for item in items
            .values_mut()
            .filter(|item| item.field_str("id") == Some("rogue_6_scrap_G_04"))
        {
            add_value(item, 3);
        }
    }
    save(state, &current)
}

pub(crate) fn on_new_floor(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let expired = inventory(current)
        .into_iter()
        .flat_map(|items| items.iter())
        .filter_map(|(inst, item)| {
            let id = item.get("id")?.as_str()?;
            let def = move_definition(pkg, id)?;
            def.str("ScrapDesc")?
                .contains("无法被携带至下一区域")
                .then(|| inst.clone())
        })
        .collect::<Vec<_>>();
    let seeds = inventory(current)
        .into_iter()
        .flat_map(|items| items.values())
        .filter(|item| item.field_str("id") == Some("rogue_6_scrap_G_19"))
        .count();
    let mut pushes = Vec::new();
    for inst in expired {
        let (item, active) = remove(current, &inst)?;
        if let Some(id) = item.field_str("id") {
            pushes.push(broke(id));
        }
        if active {
            pushes.push(vehicle_change());
        }
    }
    if let Some(id) = seed_id(pkg) {
        for _ in 0..seeds {
            pushes.extend(gain(state, pkg, current, id, now)?);
        }
    }
    Ok(pushes)
}
