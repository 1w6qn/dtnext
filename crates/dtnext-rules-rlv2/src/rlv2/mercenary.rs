use dtnext_rules_core::prelude::*;
use super::*;
use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE, official_skills};
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER, SKIN_TABLE, SKINS_CONTAINER};
use std::collections::BTreeMap;

pub(super) use super::event_kind::EMERGENCY_AID as NODE;
pub(super) const STATE: &str = "MERCENARY";
const THEME: &str = "rogue_6";
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HiringTerms {
    base_price: i64, free_range: [usize; 2], size: usize,
    pub(super) purchase_limit: i64, pub(super) refresh_limit: i64, pub(super) refresh_step: i64,
}
pub(super) fn hiring_terms(pkg: &Package) -> RuleResult<&'static HiringTerms> {
    if !pkg.allows_custom_rlv2_rules() {
        return Err(RuleError::bad_request("当前原包没有临时雇佣的基础标价、货位和刷新费，未变更已有名单"));
    }
    hiring_terms_data()
}
pub(in crate::rlv2) fn validate_catalog() -> RuleResult {
    hiring_terms_data().map(|_| ())
}

fn hiring_terms_data() -> RuleResult<&'static HiringTerms> {
    static DATA: std::sync::OnceLock<RuleResult<HiringTerms>> = std::sync::OnceLock::new();
    DATA.get_or_init(|| {
        let data: HiringTerms = serde_json::from_value(crate::rlv2::catalog::table("rogue_6.hiring").clone())
            .map_err(|e| RuleError::internal(format!("data/rlv2.json: rogue_6.hiring: {e}")))?;
        RuleError::internal_if(data.base_price < 0 || data.purchase_limit < 0 || data.refresh_limit <= 0
            || data.refresh_step < 0 || data.refresh_step.checked_mul(data.refresh_limit.saturating_add(1)).is_none()
            || data.free_range[1].checked_sub(data.free_range[0]).and_then(|n| n.checked_add(1)).is_none()
            || data.free_range[1] > data.size, "data/rlv2.json: rogue_6.hiring 的价格或数量无效")?;
        Ok(data)
    }).as_ref().map_err(Clone::clone)
}
const BATTLE_SQUAD: &[&str] = &["rlv2", "battle", "mercenaries"];

pub(super) fn in_troop(current: &Value, char_id: &str, mercenary_only: bool) -> bool {
    current["troop"]["chars"].as_object()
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
) -> RuleResult<Vec<Value>> {
    let terms = hiring_terms(pkg)?;
    let predefined = pkg.rogue_root()
        .and_then(|root| root.table("Constant"))
        .and_then(|constant| constant.list("PredefinedChars")).or_bad_request("原包缺少预定义雇员类型")?;
    let special: BTreeMap<&str, i64> = dtnext_data::record::key_values(Some(predefined))
        .filter_map(|(id, row)| {
            let kind = row.i64("RecruitType")?;
            matches!(kind, 6 | 8).then_some((id, kind))
        })
        .collect();
    let mut pools = [Vec::new(), Vec::new(), Vec::new()];
    let items = detail.list("Items").or_bad_request("原包缺少可核对的临时雇员")?;
    for entry in items.records() {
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
    let mut rng = SeededRng::new(seed(now, THEME, &format!("employ|{event}|{generation}")));
    let free = terms.free_range[0] + rng_below(&mut rng, terms.free_range[1] - terms.free_range[0] + 1);
    let mut selection = Vec::new();
    for (group, pool) in pools.iter_mut().enumerate() {
        let target = if group < 2 { free } else { terms.size };
        while selection.len() < target && !pool.is_empty() {
            let index = rng_below(&mut rng, pool.len());
            selection.push((pool.swap_remove(index), group < 2));
        }
    }
    let companion = has_relic(current, "rogue_6_relic_cargo_10");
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
    Ok(selection
        .into_iter()
        .enumerate()
        .map(|(index, (id, free))| {
            let base = if free { 0 } else { terms.base_price };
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
        .collect())
}

pub(super) fn refresh_cost(pkg: &Package, current: &Value, node_type: i64, base: i64) -> i64 {
    let Some(node)=pkg.enum_name("enum__Torappu_RoguelikeEventType",node_type) else {return base.max(0);};
    let all=crate::rlv2::buffs::View::new(THEME).with_package(pkg).with_current(current).phase("shop");
    let delta:i64=all.iter("shop","shop_refresh_cost_node").filter(|b|b.text("node").as_deref()==Some(node))
        .filter_map(|b|b.num("delta")).map(|n|n as i64).sum();
    base.saturating_add(delta).max(0)
}

pub(super) fn character(pkg: &Package, char_id: &str, inst: i64) -> Option<Value> {
    let data = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?;
    let phase = data.list("Phases")?.len().checked_sub(1)?.min(2);
    let rarity = usize::try_from(dtnext_rules_core::character::character_rarity(&data)?).ok()?;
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
pub(super) fn record_squad(state: &mut PlayerState, squad: &Value) -> RuleResult {
    let mut selected = Vec::new();
    for slot in squad["slots"].array_items()
    {
        let inst = some_or!(slot["charInstId"].as_i64().filter(|n| *n > 0).map(|n| n.to_string()), continue);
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

pub(super) fn retire(state: &mut PlayerState, snapshot: &Value) -> RuleResult<Option<Value>> {
    let mut leaving = Vec::new();
    let mut retired = 0;
    for inst in snapshot["mercenaries"].array_items()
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
        push::message("rlv2MercenaryLeave", json!({"charIdList": leaving}))
    }))
}
