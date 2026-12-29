mod alchemy;
mod carry;
mod development;
mod exchange;
mod fragments;

pub use alchemy::{alchemy, alchemy_reward};
pub(crate) use alchemy::{
    open_alchemy, ordinary_relic, relic_candidates, reward_candidates, selected_items,
    write_current,
};
pub use carry::set_troop_carry;
pub(crate) use carry::{
    check_move, move_cost, refresh_troop, tinman_recruit_hope_delta, update_troop_weights,
};
pub(crate) use development::{
    battle_exp, battle_exp_bonus, battle_rewards, development_runes, finish_battle,
    finish_narrator, initialise, narrator, on_floor, on_node,
};
pub(crate) use exchange::{enqueue_exchange, resolve_exchange};
use fragments::{active, check_pack_access, consume, fragment_kind};
pub use fragments::lose_fragment;
pub(crate) use fragments::{
    add_fragment, consume_item, current, dict_entry, limit_bonus, random_fragment,
    refresh_fragment_weights, total_weight, update_weight,
};
pub(super) use fragments::available_fragments;

use dtnext_rules_core::prelude::*;
use std::collections::BTreeSet;
use crate::archive::relics::unavailable;
use super::weights::AlchemyPool;
use crate::runtime::pending::PendingQueue;
use crate::*;

pub(crate) const THEME: &str = "rogue_4";
pub(crate) const IDEA: &str = "rogue_4_fragment_I_1";
pub(crate) const EV_ALCHEMY: i64 = 131_072;
pub(crate) const INSPIRATION: i64 = 1;
pub(crate) const WISH: i64 = 2;
pub(crate) const IDEA_TYPE: i64 = 3;

const SLOT: &str = "/module/fragment/fragments";
const FRAGMENT: &[&str] = &["rlv2", "current", "module", "fragment"];
const TINMAN: &str = "char_4151_tinman";

pub(crate) fn table(pkg: &Package) -> Option<Record<'_>> {
    pkg.rogue_module(THEME)?
        .table("Fragment")
}

pub(crate) fn buff_amount(pkg: &Package, current: &Value, key: &str, entry: &str) -> i64 {
    buffs(pkg, current)
        .filter(|buff| buff.key == key)
        .filter_map(|buff| buff.num(entry))
        .map(|amount| amount as i64)
        .sum()
}

pub(crate) fn buffs<'a>(pkg: &'a Package, current: &'a Value) -> impl Iterator<Item = RelicBuff> + 'a {
    crate::content::inventory_buffs(pkg, current, THEME, true)
}

pub fn use_inspiration(
    state: &mut PlayerState,
    pkg: &Package,
    _now: i64,
    index: &str,
) -> RuleResult<Vec<Value>> {
    let mut current = current(state)?;
    check_pack_access(&current)?;
    let slot = active(&current, index)?;
    let id = slot["id"].as_str().or_internal("思绪编号缺失")?;
    if fragment_kind(pkg, id)? != INSPIRATION
        || !current["module"]["fragment"]["currInspiration"].is_null()
    {
        return Err(RuleError::bad_request("当前无法使用这缕灵感"));
    }
    let ordinal =
        crate::ext::ext_get_i64(state, &["rlv2", "run", "sarkaz", "inspiration"]).unwrap_or(0);
    let inspiration = json!({ "instId": index, "id": id, "ei": ordinal });
    consume(&mut current, [index]);
    current["module"]["fragment"]["fragments"][index]["ei"] = json!(ordinal);
    current["module"]["fragment"]["currInspiration"] = inspiration;
    let (limit, shield) = buffs(pkg, &current)
        .filter(|buff| buff.key == "inspiration_extra_reward")
        .fold((0, 0), |(limit, shield), buff| {
            let count = buff.num("count").unwrap_or(0.0) as i64;
            match buff.text("id").as_deref() {
                Some("rogue_4_max_weight") => (limit + count, shield),
                Some("rogue_4_shield") => (limit, shield + count),
                _ => (limit, shield),
            }
        });
    limit_bonus(&mut current, limit);
    if shield != 0 {
        add_property_i64(&mut current["player"], "shield", shield);
    }
    run_counter_add(state, &["sarkaz", "inspiration"], 1);
    crate::rogue_4_relics::inspiration_used(pkg, &mut current);
    write_current(state, current)?;
    Ok(Vec::new())
}
