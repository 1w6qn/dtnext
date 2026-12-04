//! 黑流树海应急助力：从主题内容生成佣兵名单，并管理一次性出战。

use super::*;
use crate::char_growth::{GAME_DATA_CLASS, GAME_DATA_TABLE, official_skills};
use crate::char_ops::{CHARACTER_TABLE, CHARS_CONTAINER, SKIN_TABLE, SKINS_CONTAINER};
use std::collections::BTreeMap;

pub(super) use super::event_kind::EMERGENCY_AID as NODE;
pub(super) const STATE: &str = "MERCENARY";
const THEME: &str = "rogue_6";
const PRICE: i64 = 4;
const BATTLE_SQUAD: &[&str] = &["rlv2", "battle", "mercenaries"];

pub(super) fn in_troop(current: &Value, char_id: &str, mercenary_only: bool) -> bool {
    current
        .pointer("/troop/chars")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|chars| chars.values())
        .any(|ch| {
            ch["charId"].as_str() == Some(char_id)
                && (!mercenary_only || ch["type"].as_str() == Some(STATE))
        })
}

pub(super) fn goods(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    gold_id: &str,
    now: i64,
    event: i64,
    generation: i64,
    discounted_slots: bool,
) -> Vec<Value> {
    let predefined = pkg
        .root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
        .and_then(|root| root.table("Constant"))
        .and_then(|constant| constant.list("PredefinedChars"));
    let special: BTreeMap<&str, i64> = predefined
        .iter()
        .flat_map(|list| (0..list.len()).filter_map(|i| list.table(i)))
        .filter_map(|row| {
            let kind = row.table("Value")?.i64("RecruitType")?;
            let id = row.str("Key")?;
            matches!(kind, 6 | 8).then_some((id, kind))
        })
        .collect();
    let mut pools = [Vec::new(), Vec::new(), Vec::new()];
    if let Some(items) = detail.list("Items") {
        for entry in (0..items.len()).filter_map(|i| items.table(i)) {
            let Some(id) = entry.str("Key") else { continue };
            if entry.table("Value").and_then(|v| v.i64("Type")) != Some(50)
                || pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id).is_none()
                || in_troop(current, id, false)
            {
                continue;
            }
            let group = match special.get(id) {
                Some(6) => 0, // 罗德岛特派优先于预备组
                Some(8) => 1,
                _ => 2,
            };
            pools[group].push(id);
        }
    }
    let mut rng = SeededRng::new(seed(now, THEME, &format!("employ|{event}|{generation}")));
    let free = 2 + rng_below(&mut rng, 2);
    let mut selection = Vec::new();
    for (group, pool) in pools.iter_mut().enumerate() {
        let target = if group < 2 { free } else { 8 };
        while selection.len() < target && !pool.is_empty() {
            let index = rng_below(&mut rng, pool.len());
            selection.push((pool.swap_remove(index), group < 2));
        }
    }
    let companion = super::blackstream_mechanics::has_relic(current, "rogue_6_relic_cargo_10");
    let discount = |id| {
        relic_buffs(pkg, THEME, id)
            .unwrap_or_default()
            .into_iter()
            .find(|buff| {
                buff.key == "shop_discount_item"
                    && buff.text("type").as_deref() == Some("CHARACTER")
            })
    };
    let slot_discount = discounted_slots
        .then(|| discount("rogue_6_employ_discount"))
        .flatten();
    let relic_discount = companion
        .then(|| discount("rogue_6_relic_cargo_10"))
        .flatten();
    selection
        .into_iter()
        .enumerate()
        .map(|(index, (id, free))| {
            let base = if free { 0 } else { PRICE };
            let mut ratio = 1.0_f64;
            for discount in [slot_discount.as_ref(), relic_discount.as_ref()].into_iter().flatten() {
                if !free && rng_chance(&mut rng, discount.num("prob").unwrap_or(1.0)) {
                    ratio *= discount.num("ratio").unwrap_or(1.0);
                }
            }
            json!({
                "index": index.to_string(), "itemId": id, "count": 1,
                "priceId": gold_id, "origCost": base, "priceCount": (base as f64 * ratio).ceil() as i64,
                "displayPriceChg": ratio != 1.0, "ban": 0,
            })
        })
        .collect()
}

pub(super) fn refresh_cost(pkg: &Package, current: &Value, base: i64) -> i64 {
    let delta = if super::blackstream_mechanics::has_relic(current, "rogue_6_band_23") {
        relic_buffs(pkg, THEME, "rogue_6_band_23")
            .unwrap_or_default()
            .into_iter()
            .find(|buff| {
                buff.key == "shop_refresh_cost_node"
                    && buff.text("node").as_deref() == Some("EMPLOY")
            })
            .and_then(|buff| buff.num("delta"))
            .unwrap_or(0.0) as i64
    } else {
        0
    };
    (base + delta).max(0)
}

pub(super) fn character(pkg: &Package, char_id: &str, inst: i64) -> Option<Value> {
    let data = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?;
    let phase = data.list("Phases")?.len().checked_sub(1)?.min(2);
    let rarity = usize::try_from(data.i64("Rarity")?).ok()?;
    let level = pkg
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .and_then(|record| record.int_lists("MaxLevel"))
        .and_then(|levels| levels.get(rarity)?.get(phase).copied())
        .filter(|level| *level > 0)
        .unwrap_or(1);
    let skills: Vec<Value> = official_skills(pkg, char_id)
        .iter()
        .map(|(id, unlock)| {
            json!({
                "skillId": id, "unlock": *unlock <= phase as i64,
                "state": 0, "specializeLevel": 0, "completeUpgradeTime": -1,
            })
        })
        .collect();
    let elite_skin = format!("{char_id}#2");
    let skin = if phase == 2
        && pkg
            .record(SKIN_TABLE, SKINS_CONTAINER, &elite_skin)
            .is_some()
    {
        elite_skin
    } else {
        format!("{char_id}#1")
    };
    Some(json!({
        "instId": inst, "charId": char_id, "type": STATE, "upgradePhase": 1, "upgradeLimited": false,
        "level": level, "exp": 0, "evolvePhase": phase, "favorPoint": 0,
        "potentialRank": 0, "mainSkillLvl": if skills.is_empty() { 1 } else { 7 },
        "skin": skin, "defaultSkillIndex": if skills.is_empty() { -1 } else { 0 },
        "skills": skills, "charBuff": [],
    }))
}

/// 开战请求的编队是离队依据，不使用战报中的部署/击杀统计。
pub(super) fn record_squad(state: &mut PlayerState, squad: &Value) -> Result<(), RuleError> {
    let mut selected = Vec::new();
    for slot in squad
        .pointer("/slots")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(inst) = slot["charInstId"]
            .as_i64()
            .filter(|n| *n > 0)
            .map(|n| n.to_string())
        else {
            continue;
        };
        if !selected.contains(&inst)
            && state
                .get(&["rlv2", "current", "troop", "chars", &inst, "type"])
                .and_then(|kind| kind.as_str().map(str::to_owned))
                .as_deref()
                == Some(STATE)
        {
            selected.push(inst);
        }
    }
    if !selected.is_empty() {
        crate::ext::ext_set(state, BATTLE_SQUAD, json!(selected))?;
    }
    Ok(())
}

pub(super) fn retire(
    state: &mut PlayerState,
    snapshot: &Value,
) -> Result<Option<Value>, RuleError> {
    let mut leaving = Vec::new();
    let mut retired = 0;
    for inst in snapshot["mercenaries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let path = ["rlv2", "current", "troop", "chars", inst];
        if let Some(ch) = state
            .get(&path)
            .filter(|ch| ch["type"].as_str() == Some(STATE))
        {
            if let Some(id) = ch["charId"].as_str() {
                leaving.push(id.to_owned());
            }
            state.remove_value_with_delta(&path)?;
            retired = retired.max(inst.parse::<i64>().unwrap_or(0));
        }
    }
    if retired > 0 {
        let path = super::recruit::RETIRED_TROOP_INST;
        let previous = crate::ext::ext_get(state, path)
            .and_then(|value| value.as_i64())
            .unwrap_or(0);
        crate::ext::ext_set(state, path, json!(retired.max(previous)))?;
        run_counter_add(state, &["retiredMercenaries"], leaving.len() as i64);
    }
    Ok((!leaving.is_empty()).then(|| {
        json!({
            "path": "rlv2MercenaryLeave", "payload": {"charIdList": leaving},
        })
    }))
}
