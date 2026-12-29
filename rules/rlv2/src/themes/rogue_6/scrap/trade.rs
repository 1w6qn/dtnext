use super::*;

pub(super) fn at_shop(current: &Value) -> Option<(String, String, i64)> {
    let CursorNode { zone_key: zone, index: node, node: map_node, .. } = cursor_node(current)?;
    let node_type = map_node.field_i64("type")?;
    let pending = current["player"]["pending"].as_array()?;
    if !shop::is_rogue_6_merchant(node_type)
        || pending.first().and_then(|event| event["type"].as_str()) != Some("BATTLE_SHOP")
    {
        return None;
    }
    Some((zone, node, node_type))
}

pub(crate) fn sell(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    inst_id: &str,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let price = inventory(current)
        .and_then(|items| items.get(inst_id))
        .and_then(|item| item.get("value"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let price = crate::rogue_6_mechanics::scrap_sale_value(pkg, current, price);
    let (item, active) = remove(current, inst_id)?;
    let mut pushes = Vec::new();
    let id = item.field_str("id").unwrap_or_default();
    add_property_i64(player, "gold", price);
    if active {
        pushes.push(broke(id));
        pushes.push(vehicle_change());
    }
    if price >= 50 && kind(pkg, id) == Some(Kind::Goods) {
        if let Some(passive) = first_instance(current, "rogue_6_scrap_P_08") {
            let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
            use crate::rogue_6_relics::{base_id, gain, random_pool};
            let mut families = BTreeSet::new();
            let pool = random_pool(state, &detail, current)
                .into_iter()
                .filter(|id| detail.dict_record("Items", id).and_then(|r| r.i64("Rarity")) == Some(4))
                .filter(|id| families.insert(base_id(id).to_owned()))
                .collect::<Vec<_>>();
            if pool.len() >= 2 {
                let seed = crate::random::keyed(state, current, "rogue_6.premium-sale", inst_id);
                let selected = pick_n(seed, &pool, 2);
                remove(current, &passive)?;
                pushes.push(broke("rogue_6_scrap_P_08"));
                for id in selected {
                    pushes.extend(gain(state, pkg, &detail, current, player, &id, now)?);
                }
            }
        }
    }
    if let Some((zone, node, _)) = at_shop(current) {
        let path = [
            "rlv2",
            "run",
            "scrapSoldAtShop",
            zone.as_str(),
            node.as_str(),
        ];
        let count = crate::ext::ext_get_i64(state, &path)
            .unwrap_or(0)
            .saturating_add(1);
        for buff in effective_buffs(pkg, current, "shop_recycle_reward") {
            let threshold = buff.num("sell_count").unwrap_or(3.) as i64;
            if count == threshold {
                add_property_i64(player, "gold", buff.num("count").unwrap_or(8.) as i64);
            }
        }
        crate::ext::ext_set_i64(state, &path, count)?;
        run_counter_add(state, &["soldScraps"], 1);
    }
    Ok(pushes)
}

pub(crate) fn consume_named(current: &mut Value, id: &str) -> RuleResult {
    let inst =
        first_instance(current, id).or_bad_request("持有的零件不足")?;
    remove(current, &inst)?;
    Ok(())
}

pub(super) fn first_instance(current: &Value, id: &str) -> Option<String> {
    inventory(current)?.iter().find_map(|(inst, item)| {
        (item.field_str("id") == Some(id)).then(|| inst.clone())
    })
}

pub(crate) fn sale_refreshes_shop(current: &Value, inst: &str) -> bool {
    at_shop(current).is_some_and(|(_, _, ty)| matches!(ty, EV_SHOP | EV_BATTLE_SHOP))
        && inventory(current)
            .and_then(|rows| rows.get(inst))
            .and_then(|v| v.get("id"))
            .and_then(Value::as_str)
            == Some("rogue_6_scrap_G_18")
}

pub fn scrap_discard(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    inst_id: &str,
) -> RuleResult<Vec<Value>> {
    let mut current = live(state)?;
    let mut player = current["player"].clone();
    let unlocked = crate::development::run_nodes(state, THEME);
    let shop = at_shop(&current).filter(|(_, _, ty)| {
        *ty == SECRET_SHOP || native_growth::amount(pkg, THEME, unlocked.as_ref(), Growth::SellScrap, None) > 0
    });
    if shop.as_ref().is_some_and(|(_, _, ty)| *ty != SECRET_SHOP)
        && player["pending"][0]["content"]["battleShop"]["hasBoss"] != true
    {
        return Err(RuleError::bad_request("行商已停业，无法出售零件"));
    }
    let refresh = shop.is_some() && sale_refreshes_shop(&current, inst_id);
    let mut pushes = if shop.is_some() {
        sell(state, pkg, &mut current, &mut player, inst_id, now)?
    } else {
        let (item, active) = remove(&mut current, inst_id)?;
        let value = item["value"].i64_or_zero().max(0);
        for buff in crate::rogue_6_relics::buffs(pkg, &current, "scrap_discard_reward") {
            if buff.text("id").as_deref() == Some("rogue_6_gold") {
                add_property_i64(&mut player, "gold", (value as f64 * buff.num("ratio_value").unwrap_or(0.)).ceil() as i64);
            }
        }
        if active {
            vec![
                broke(item.get("id").and_then(Value::as_str).unwrap_or_default()),
                vehicle_change(),
            ]
        } else {
            Vec::new()
        }
    };
    if let Some((zone, node, _)) = shop {
        let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
        let mut pending = PendingQueue::take(&mut player);
        if let Some(index) = crate::shop::find_shop_event(pending.as_slice()) {
            let seq = pending.as_slice()[index].field_str("index")
                .and_then(|s| s.strip_prefix("e_"))
                .and_then(|s| s.parse().ok());
            if let Some(shop) = pending.get_mut(index).and_then(|event| event.pointer_mut("/content/battleShop")) {
                if refresh {
                    let seq = seq.or_internal("商店事件缺少 index")?;
                    if crate::shop::refresh_rogue_6_shelf(
                        state, pkg, &current, &detail, shop, now, seq,
                    )? {
                        crate::shop::project_rogue_6_shelf(&mut current, &zone, &node, shop);
                        state.set_value(
                            &["rlv2", "current", "module", "gridZone"],
                            &current["module"]["gridZone"],
                        )?;
                    }
                }
                crate::shop::sync_rogue_6_scrap_recycle(pkg, shop, &current, &detail);
            }
        }
        pending.install(&mut player);
    }
    if overloaded(&current) {
        pushes.push(push::scrap_limit());
    }
    save(state, &current)?;
    if player != current["player"] {
        state.save_part("player", player)?;
    }
    if current["inventory"].is_object() {
        state.save_part("inventory", &current["inventory"])?;
    }
    Ok(pushes)
}

pub(crate) fn consume_by_kind(
    pkg: &Package,
    current: &mut Value,
    required: Kind,
    count: usize,
    seed: Option<u64>,
) -> RuleResult<Option<Value>> {
    let mut ids = inventory(current)
        .into_iter()
        .flat_map(|rows| rows.iter())
        .filter(|(_, row)| {
            row.field_str("id")
                .and_then(|id| kind(pkg, id))
                == Some(required)
        })
        .map(|(inst, row)| {
            (
                row.field_i64("value").unwrap_or(0),
                inst.clone(),
            )
        })
        .collect::<Vec<_>>();
    RuleError::reject_if(ids.len() < count, "可用零件不足")?;
    ids.sort_unstable();
    if let Some(seed) = seed {
        dtnext_rules_core::random::shuffle_prefix(&mut SeededRng::new(seed), &mut ids, count);
    }
    let mut active_removed = false;
    for (_, inst) in ids.into_iter().take(count) {
        active_removed |= remove(current, &inst)?.1;
    }
    Ok(active_removed.then(vehicle_change))
}
