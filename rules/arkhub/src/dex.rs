use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::ACTIVITY_TABLE;
use dtnext_rules_core::{
    random::{fnv1a_from, RandomSource, SeededRng},
    RuleError,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod capture;
mod creatures;
mod duel;
mod encounter;
mod items;
mod rewards;

use super::{progress, PHASE_TWO};
pub use creatures::{apply_exchange, prepare_exchange};
pub use duel::DuelLineup;

const STATE: &[&str] = &["dnExt", "arkhub", "dex"];
const CAPTURE_GUIDE: &[&str] = &["dnExt", "arkhub", "guideFlags", "capture_catch_guide_02"];
const INTRO_GUIDE: &[&str] = &["dnExt", "arkhub", "guideFlags", "capture_catch_guide_01"];
const OK: u32 = 100;
const GOLD_ID: i64 = 5001;
const CAPTURE_STANDARD: u32 = 1;
const CAPTURE_PHEROMONE: u32 = 2;
const INSTANCE_BASE: u64 = 0x1_0000_0000;
const MAX_JSON_ID: u64 = (1 << 53) - 1;
const PROTECTED_MAP: i64 = -820747951;

#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Dex {
    coin: i64,
    supply_day: Option<i64>,
    supply_days: i64,
    phase_two_supply_days: i64,
    pheromone_scans: i64,
    duel_count: i64,
    pending_duel: Option<PendingDuel>,
    last_duel_settlement: Option<Value>,
    trade: Option<Trade>,
    sold_day: Option<i64>,
    sold: BTreeMap<i64, i64>,
    items: BTreeMap<i64, i64>,
    active_lure: Option<ActiveLure>,
    scanned_pheromones: BTreeMap<u64, i64>,
    sequence: u64,
    encounter: Option<Encounter>,
    collection: BTreeMap<i64, Species>,
    creatures: BTreeMap<u64, Creature>,
    following_creature_unique_id: u64,
    squads: Vec<Squad>,
    glimmer_unlocked: bool,
    protected_unlocked: bool,
}

impl Dex {
    fn next_creature_id(&mut self) -> RuleResult<u64> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .filter(|&sequence| sequence <= MAX_JSON_ID - INSTANCE_BASE)
            .or_internal("奇象编号耗尽")?;
        Ok(INSTANCE_BASE + self.sequence)
    }

    fn collect_creature(&mut self, creature: Creature, species: Species) -> &Species {
        let record = self
            .collection
            .entry(species.template_id)
            .and_modify(|entry| {
                entry.active |= species.active;
                entry.personas.insert(creature.persona);
            })
            .or_insert(species);
        record.caught_count = record.caught_count.saturating_add(1);
        self.creatures.insert(creature.unique_id, creature);
        record
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActiveLure {
    item_id: i64,
    uses: i64,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Species {
    template_id: i64,
    rarity: i64,
    alter_of: Option<i64>,
    active: bool,
    personas: BTreeSet<u32>,
    #[serde(default)]
    caught_count: u32,
}

impl Species {
    fn collection_entry(&self) -> Value {
        let persona = self.personas.iter().fold(0_u32, |mask, &bit| mask | bit);
        json!({"templateId": self.template_id, "persona": persona, "caughtCount": self.caught_count})
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Creature {
    unique_id: u64,
    template_id: i64,
    persona: u32,
    rarity: i64,
    liked: bool,
    #[serde(default)]
    gain_time: i64,
    #[serde(default)]
    source: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Encounter {
    map_id: i64,
    #[serde(default)]
    area_id: Option<i64>,
    #[serde(default)]
    guide: bool,
    stage_id: String,
    capture_type: u32,
    battle_id: Option<String>,
    creatures: Vec<Creature>,
    species: Vec<Species>,
    uses_lure: bool,
    bag_limit: usize,
    #[serde(default)]
    pheromone: Option<Pheromone>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pheromone {
    id: u64,
    template_id: i64,
    persona: u32,
    map_id: i64,
    expires_at: i64,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Squad {
    squad_idx: usize,
    slot: Vec<Slot>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Slot {
    slot_idx: usize,
    creature_unique_id: u64,
}

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PendingDuel {
    battle_id: u64,
    mode: i64,
    #[serde(default)]
    npc_battle_id: i64,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Trade {
    wanting: i64,
    giving: u64,
    timestamp: i64,
}

pub(super) fn execute(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    action: &str,
    args: &Value,
) -> RuleResult<Value> {
    RuleError::reject_if(
        !args.is_object() && !args.is_null(),
        "ArkDex arguments must be an object",
    )?;
    let saved = state.get(STATE);
    let mut dex = load_dex(saved.as_ref())?;
    let content = || Content::load(package);
    let uid = state.uid().unwrap_or_default();
    let result = match action {
        "profileDex" => return Ok(profile(&dex)),
        "getCaptureInfo" if args.get("pheromone").is_some() => {
            return capture::pheromone_info(&dex, &content()?, now, args);
        }
        "getCaptureInfo" => return capture::info(&dex, args),
        "getShopInfo" => return items::shop_info(&dex, &content()?, now),
        "joinDuel" => duel::join(state, &mut dex, package, now, args, &uid)?,
        "settleDuel" | "settleMultiplayerDuel" => duel::settle(
            state,
            &mut dex,
            &content()?,
            args,
            action == "settleMultiplayerDuel",
            &uid,
        )?,
        "cancelDuel" => duel::cancel(&mut dex, args),
        "presetCreatureExchange" => creatures::preset_exchange(&mut dex, &content()?, now, args)?,
        "prepareCapture" | "prepareGuideCapture" => {
            let guide = action == "prepareGuideCapture";
            if guide && (args["mapId"] != -820616879 || state.get_i64_or_zero(CAPTURE_GUIDE) != 0) {
                return Err(RuleError::bad_request("奇象捕捉引导未开放"));
            }
            capture::prepare(&mut dex, &content()?, now, args, &uid, guide)?
        }
        "startCapture" => capture::start(&mut dex, &content()?, now, args, &uid)?,
        "endCapture" => capture::finish(state, &mut dex, package, now, args, &uid)?,
        "buyItem" => items::buy_item(&mut dex, &content()?, now, args)?,
        "useItem" => items::use_item(&mut dex, &content()?, now, args, &uid)?,
        "claimDailySupply" => {
            let unlocked = state
                .get_i64(CAPTURE_GUIDE)
                .map_or(!dex.collection.is_empty(), |step| step == 2);
            RuleError::reject_if(!unlocked, "请先完成奇象捕捉引导")?;
            rewards::daily_supply(&mut dex, &content()?, now)?
        }
        "claimGuideReward" => {
            let Some(grant) = rewards::claim_guide(state, &mut dex, package, now, args)? else {
                return Ok(
                    json!({"code": OK, "coin": dex.coin, "claimed": false, "itemChanges": []}),
                );
            };
            grant
        }
        "deleteCreature" => creatures::delete_creatures(&mut dex, args)?,
        "setCreatureLike" => creatures::set_like(&mut dex, args)?,
        "setFollowingCreature" => creatures::set_following(&mut dex, args)?,
        "setCreatureSquad" => creatures::set_squads(&mut dex, &content()?, args)?,
        _ => {
            return Err(RuleError::bad_request(format!(
                "Unknown ArkDex action: {action}"
            )))
        }
    };
    save_dex(state, dex, saved.as_ref())?;
    Ok(result)
}

fn load_dex(saved: Option<&Value>) -> RuleResult<Dex> {
    let mut dex = saved
        .map(Dex::deserialize)
        .transpose()
        .map(|dex| dex.unwrap_or_default())
        .map_err(|err| RuleError::internal(format!("Invalid ArkDex state: {err}")))?;
    // 早期图鉴未记录累计获得次数，只能从已解锁特性及现存个体还原下限。
    for species in dex.collection.values_mut().filter(|row| row.caught_count == 0) {
        let owned = dex
            .creatures
            .values()
            .filter(|c| c.template_id == species.template_id)
            .count();
        species.caught_count = owned.max(species.personas.len()) as u32;
    }
    Ok(dex)
}

fn save_dex(state: &mut PlayerState, dex: Dex, saved: Option<&Value>) -> RuleResult {
    let counters = [
        ("creatureCollected", dex.collection.len() as i64),
        (
            "alterCollected",
            dex.collection
                .values()
                .filter(|species| species.alter_of.is_some())
                .count() as i64,
        ),
        (
            "activeCreatureCollected",
            dex.collection
                .values()
                .filter(|species| species.active)
                .count() as i64,
        ),
        ("pheromoneScans", dex.pheromone_scans),
        ("duelCount", dex.duel_count),
        ("dailySupplyDays", dex.supply_days),
        ("phaseTwoSupplyDays", dex.phase_two_supply_days),
    ];
    for (name, value) in counters {
        if value > 0 {
            state.set_i64(&super::private(name), value)?;
        }
    }
    let updated = serde_json::to_value(dex)
        .map_err(|err| RuleError::internal(format!("Cannot serialize ArkDex state: {err}")))?;
    if saved != Some(&updated) {
        state.set_value(STATE, updated)?;
    }
    Ok(())
}

pub(super) struct Content<'a> {
    package: &'a Package,
    activity: Record<'a>,
    module: Record<'a>,
    items: Record<'a>,
}

impl<'a> Content<'a> {
    pub(super) fn load(package: Option<&'a Package>) -> RuleResult<Self> {
        let load = || {
            let package = package?;
            let root = package.root(ACTIVITY_TABLE)?;
            let activity = super::configuration(package)?;
            Some(Self {
                package,
                activity,
                module: activity.table("ModuleData")?.table("ArkdexModule")?,
                items: root.table("ArkhubData")?,
            })
        };
        load().or_internal("ArkDex activity content is unavailable")
    }

    pub(super) fn limit(&self, key: &str) -> RuleResult<usize> {
        self.module
            .table("DexConstData")
            .and_then(|row| row.i64(key))
            .and_then(|limit| usize::try_from(limit).ok())
            .filter(|&limit| limit > 0)
            .ok_or_else(|| RuleError::internal(format!("Missing ArkDex limit: {key}")))
    }

    fn item(&self, id: i64) -> Option<Record<'a>> {
        values(self.items, "ItemData").find(|item| item.i64("ItemNumId") == Some(id))
    }
}

fn values<'a>(record: Record<'a>, field: &str) -> impl Iterator<Item = Record<'a>> + Clone {
    record.records(field).filter_map(|row| row.table("Value"))
}

fn string_entry<'a>(record: Record<'a>, field: &str, key: &str) -> Option<Record<'a>> {
    record.list(field)?.find_by_str("Key", key)
}

fn int_value<'a>(record: Record<'a>, field: &str, key: i64) -> Option<Record<'a>> {
    record.list(field)?.find_by_i64("Key", key)?.table("Value")
}

fn integer(args: &Value, field: &str) -> RuleResult<i64> {
    args[field]
        .as_i64()
        .ok_or_else(|| RuleError::bad_request(format!("{field} must be an integer")))
}

fn id(value: &Value) -> RuleResult<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .ok_or_else(|| {
            RuleError::bad_request("Creature ID must be an unsigned integer or decimal string")
        })
}

fn array<'a>(args: &'a Value, field: &str) -> RuleResult<&'a [Value]> {
    args[field]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| RuleError::bad_request(format!("{field} must be an array")))
}

fn count(args: &Value) -> RuleResult<i64> {
    let count = args
        .get("count")
        .map_or(Ok(1), |_| integer(args, "count"))?;
    RuleError::reject_if(count <= 0, "count must be positive")?;
    Ok(count)
}

fn missing_creature(id: u64) -> RuleError {
    RuleError::bad_request(format!("ArkDex creature {id} is not owned"))
}

fn millis(now: i64) -> i64 {
    now.saturating_mul(1000)
}

fn request_rng(args: &Value, now: i64, sequence: u64, uid: &str) -> RuleResult<SeededRng> {
    let seed = match args.get("seed") {
        Some(value) => value
            .as_u64()
            .or_bad_request("seed must be an unsigned integer")?,
        None => player_seed(uid, now as u64 ^ sequence.rotate_left(32)),
    };
    Ok(SeededRng::new(seed))
}

fn player_seed(uid: &str, seed: u64) -> u64 {
    fnv1a_from(seed, &[uid.as_bytes()])
}

fn random_index(rng: &mut SeededRng, len: usize) -> usize {
    (rng.next_f64() * len as f64) as usize
}

fn owned_items(dex: &Dex) -> Vec<Value> {
    dex.items
        .iter()
        .map(|(&item_id, &count)| json!({ "itemId": item_id, "count": count }))
        .collect()
}

fn profile(dex: &Dex) -> Value {
    json!({
        "coin": dex.coin,
        "dailyTaskTs": dex.supply_day.map(dtnext_rules_core::reset::game_day_start_from_key),
        "items": owned_items(dex),
        "activeLure": dex.active_lure,
        "collection": dex.collection.values().map(Species::collection_entry).collect::<Vec<_>>(),
        "creatures": dex.creatures.values().collect::<Vec<_>>(),
        "creatureCollected": dex.collection.len(),
        "alterCollected": dex.collection.values().filter(|species| species.alter_of.is_some()).count(),
        "activeCreatureCollected": dex.collection.values().filter(|species| species.active).count(),
        "followingCreatureUniqueId": dex.following_creature_unique_id,
        "followingCreatureTemplateId": following_template(dex),
        "squads": dex.squads,
        "trade": dex.trade,
        "glimmerUnlocked": dex.glimmer_unlocked || dex.protected_unlocked,
        "protectedUnlocked": dex.protected_unlocked,
    })
}

fn following_template(dex: &Dex) -> i64 {
    dex.creatures
        .get(&dex.following_creature_unique_id)
        .map_or(0, |creature| creature.template_id)
}

fn brief(creature: &Creature) -> Value {
    json!({ "uniqueId": creature.unique_id, "templateId": creature.template_id, "persona": creature.persona })
}

fn weighted<T>(
    rng: &mut SeededRng,
    entries: impl Iterator<Item = (usize, T)> + Clone,
) -> Option<T> {
    let total = entries.clone().map(|(weight, _)| weight).sum();
    let mut roll = random_index(rng, total);
    for (weight, item) in entries {
        if roll < weight {
            return Some(item);
        }
        roll -= weight;
    }
    None
}
