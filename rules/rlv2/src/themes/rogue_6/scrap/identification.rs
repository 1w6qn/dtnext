use super::pool::cultivated;
use super::trade::at_shop;
use super::*;

#[derive(Default)]
pub struct ScrapIdentifyOutcome {
    pub scrap: Vec<Value>,
    pub legacy: Vec<Value>,
    pub push_messages: Vec<Value>,
}

pub fn scrap_identify(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> RuleResult<ScrapIdentifyOutcome> {
    let mut current = live(state)?;
    RuleError::reject_if(at_shop(&current).is_none_or(|(_, _, kind)| kind != SECRET_SHOP), "仅可在秘境行商培育种子")?;
    RuleError::reject_if(!(1..=3).contains(&count), "每次只能培育 1 至 3 枚种子")?;
    let seed_item = seed_id(pkg).or_internal("种子配置缺失")?;
    let mut seeds = inventory(&current)
        .into_iter()
        .flat_map(|items| items.iter())
        .filter(|(_, item)| item.field_str("id") == Some(seed_item))
        .map(|(inst, _)| inst.clone())
        .collect::<Vec<_>>();
    seeds.sort_unstable_by(|a, b| (a.len(), a).cmp(&(b.len(), b)));
    RuleError::reject_if(seeds.len() < count as usize, "种子不足")?;
    let detail = pkg.rogue_detail(THEME).or_internal("黑流树海内容缺失")?;
    let mut pool = candidates(pkg, |_| true)
        .into_iter()
        .filter(|id| cultivated(id))
        .map(|id| (id, false))
        .collect::<Vec<_>>();
    if current["game"]["mode"].as_str() == Some("NORMAL") {
        for row in detail.records("LegacyItems") {
            let (Some(id), Some(data)) = (row.str("Key"), row.table("Value")) else {
                continue;
            };
            if data.bool("HideLegacyItem") == Some(false) && find_relic(pkg, THEME, id).is_some() {
                pool.push((id.to_string(), true));
            }
        }
    }
    RuleError::internal_if(pool.is_empty(), "种子培育奖池为空")?;
    let mut result = ScrapIdentifyOutcome::default();
    let mut player = current["player"].clone();
    let unlocked = crate::development::run_nodes(state, THEME);
    let gold = native_growth::amount(pkg, THEME, unlocked.as_ref(), Growth::LegacyGold, None);
    for inst_id in seeds.into_iter().take(count as usize) {
        let mut rng = SeededRng::new(crate::random::keyed(state, &current, "rogue_6.identify", &inst_id));
        remove(&mut current, &inst_id)?;
        let (id, is_legacy) = &pool[rng_below(&mut rng, pool.len())];
        if *is_legacy {
            if !relic_ids(&current).any(|owned| owned == id) {
                add_inventory_relic(state, &mut current, id, now)?;
            }
            if gold > 0 {
                add_property_i64(&mut player, "gold", gold);
            }
            result.legacy.push(json!({"id":id,"count":1}));
        } else {
            result
                .push_messages
                .extend(gain(state, pkg, &mut current, id, now)?);
            result.scrap.push(json!({"id":id,"count":1}));
        }
    }
    run_counter_add(state, &["seedsGrown"], count);
    save(state, &current)?;
    if !result.legacy.is_empty() {
        state.set_value(
            &["rlv2", "current", "inventory", "relic"],
            &current["inventory"]["relic"],
        )?;
    }
    let mut pending = PendingQueue::take(&mut player);
    if let Some(shop) = pending.get_mut(0).and_then(|event| event.pointer_mut("/content/battleShop")) {
        crate::shop::sync_rogue_6_scrap_recycle(pkg, shop, &current, &detail);
    }
    pending.install(&mut player);
    if player != current["player"] {
        state.save_part("player", player)?;
    }
    Ok(result)
}
