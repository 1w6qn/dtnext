mod assist;
mod recruit;
mod training;

pub(super) use assist::set_assist;
use recruit::PoolKind;
pub(super) use recruit::{recruit_direct, recruit_normal};
pub(super) use training::{battle_level_cap, upgrade};

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use dtnext_rules_core::prelude::*;
use dtnext_data::List;
use dtnext_rules_core::character::{char_rarity, character_rarity, AMIYA};
use serde::{Deserialize, Deserializer, Serialize};
use super::{entries, rows, strings, Content, Progress, Upgrade};
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::random;

const PITY: &[&str] = &["halfidle", "normalPity"];

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Troop {
    #[serde(rename = "char", alias = "chars")]
    pub(super) chars: BTreeMap<String, Operator>,
    pub(super) trap: Vec<String>,
    pub(super) npc: Vec<String>,
    pub(super) assist: Vec<Value>,
    #[serde(deserialize_with = "bool_from_save")]
    pub(super) extra_assist: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Operator {
    pub(super) inst_id: i64,
    pub(super) char_id: String,
    pub(super) level: i64,
    #[serde(alias = "skillLvlWithSpec")]
    pub(super) skill_lvl: i64,
    pub(super) evolve_phase: i64,
    #[serde(deserialize_with = "bool_from_save")]
    pub(super) is_assist: bool,
    pub(super) default_skill_id: String,
    pub(super) default_equip_id: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Recruit {
    pub(super) pool_gain: BTreeMap<String, Vec<String>>,
    pub(super) pool_times: BTreeMap<String, i64>,
}

fn bool_from_save<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    match Value::deserialize(deserializer)? {
        Value::Bool(value) => Ok(value),
        Value::Number(value) if value.as_i64() == Some(0) => Ok(false),
        Value::Number(value) if value.as_i64() == Some(1) => Ok(true),
        _ => Err(serde::de::Error::custom("次生预案布尔值无效")),
    }
}

type OwnedInstances = BTreeMap<String, Arc<str>>;

pub(super) fn owned(player: &mut PlayerState) -> OwnedInstances {
    player
        .object_rows(&["troop", "chars"])
        .into_iter()
        .flatten()
        .filter_map(|(inst, row)| Some((row.get_str("charId")?.into_owned(), Arc::clone(inst))))
        .collect()
}

fn initial_operator(package: &Package, id: &str) -> bool {
    id == AMIYA || char_rarity(package, id).is_some_and(|rank| rank <= 2)
}

fn recorded(recruit: &Recruit, id: &str) -> bool {
    recruit
        .pool_gain
        .values()
        .flatten()
        .any(|gained| gained == id)
}

fn appointed(troop: &Troop, recruit: &Recruit, id: &str) -> bool {
    recorded(recruit, id)
        || troop.npc.iter().any(|npc| npc == id)
        || troop.chars.values().any(|operator| operator.char_id == id && !operator.is_assist)
}

fn assist_id(assist: &Value) -> Option<&str> {
    assist.get("charId")?.as_str()
}

impl Troop {
    fn has_assist(&self, id: &str) -> bool {
        self.assist.iter().any(|slot| assist_id(slot) == Some(id))
    }
}

pub(super) fn can_deploy(
    owned: &OwnedInstances,
    progress: &Progress,
    operator: &Operator,
) -> bool {
    let id = &operator.char_id;
    if progress.troop.npc.contains(id) {
        return true;
    }
    if operator.is_assist {
        return progress.troop.has_assist(id);
    }
    owned.contains_key(id)
}

fn add_operator(
    chars: &mut BTreeMap<String, Operator>,
    package: &Package,
    id: &str,
    is_assist: bool,
) -> RuleResult {
    if let Some(operator) = chars.values_mut().find(|operator| operator.char_id == id) {
        operator.is_assist |= is_assist;
        return Ok(());
    }
    let rarity = char_rarity(package, id)
        .ok_or_else(|| RuleError::internal(format!("次生预案缺少干员配置 {id}")))?;
    // 活动干员使用独立实例编号，包括尚未持有的已任命干员。
    let inst_id = chars
        .values()
        .map(|operator| operator.inst_id)
        .max().unwrap_or(0).checked_add(1).or_internal("次生预案干员实例编号超限")?;
    chars.insert(
        inst_id.to_string(),
        Operator {
            char_id: id.to_owned(),
            inst_id,
            level: 1,
            skill_lvl: i64::from(rarity >= 2),
            is_assist,
            ..Operator::default()
        },
    );
    Ok(())
}

pub(super) fn init(
    progress: &mut Progress,
    content: &Content<'_>,
    player: &mut PlayerState,
    package: &Package,
) -> RuleResult {
    for (id, pool) in entries(content.detail.list("GachaPoolData")) {
        progress
            .recruit
            .pool_times
            .entry(id.to_owned())
            .or_default();
        if PoolKind::read(pool).is_some_and(PoolKind::mobile) {
            let gained = progress.recruit.pool_gain.entry(id.to_owned()).or_default();
            for id in gained.iter() {
                if !progress.troop.npc.contains(id) {
                    progress.troop.npc.push(id.clone());
                }
            }
        }
    }
    for id in &progress.troop.npc {
        add_operator(&mut progress.troop.chars, package, id, false)?;
    }
    for id in owned(player).keys() {
        if initial_operator(package, id) {
            add_operator(&mut progress.troop.chars, package, id, false)?;
        }
    }
    super::tech::sync_assists(progress, content)
}
