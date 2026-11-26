//! ArkDex rules backed by the activity content package. The shard can freeze the
//! changed `dnExt` partition after execution, including generated encounter data.

use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{RuleError, SeededRng, WorkshopRng};

mod play;
use play::*;

const STATE: &[&str] = &["dnExt", "arkhub", "dex"];
const OK: u32 = 100;
const GOLD_ID: i64 = 5001;
const SCAN_REWARD: i64 = 15;
const MAX_ENCOUNTER: usize = 10;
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
    captured: i64,
    duel_count: i64,
    pending_duel: Option<PendingDuel>,
    last_duel_settlement: Option<Value>,
    trade: Option<Trade>,
    sold_day: Option<i64>,
    sold: BTreeMap<i64, i64>,
    items: BTreeMap<i64, i64>,
    active_lure: Option<ActiveLure>,
    sequence: u64,
    encounter: Option<Encounter>,
    collection: BTreeMap<i64, Species>,
    creatures: BTreeMap<u64, Creature>,
    following_creature_unique_id: u64,
    squads: Vec<Squad>,
    protected_unlocked: bool,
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
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Creature {
    unique_id: u64,
    template_id: i64,
    persona: u32,
    rarity: i64,
    liked: bool,
    source_uid: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Encounter {
    map_id: i64,
    stage_id: String,
    capture_type: u32,
    battle_id: Option<String>,
    creatures: Vec<Creature>,
    species: Vec<Species>,
    uses_lure: bool,
    bag_limit: usize,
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
    unlock_protected: bool,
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
) -> Result<Value, RuleError> {
    match action {
        "profileDex"
        | "getCaptureInfo"
        | "startCapture"
        | "endCapture"
        | "getShopInfo"
        | "buyItem"
        | "useItem"
        | "claimDailySupply"
        | "deleteCreature"
        | "setCreatureLike"
        | "setFollowingCreature"
        | "setCreatureSquad"
        | "joinDuel"
        | "registerMultiplayerDuel"
        | "unlockArea"
        | "settleDuel"
        | "cancelDuel"
        | "presetCreatureExchange" => {}
        _ => {
            return Err(RuleError::bad_request(format!(
                "Unknown ArkDex action: {action}"
            )))
        }
    }
    if !args.is_object() && !args.is_null() {
        return Err(RuleError::bad_request("ArkDex arguments must be an object"));
    }
    let saved = state.get(STATE);
    let mut dex = load_dex(saved.as_ref())?;
    let content = || Content::load(package);
    let uid = state.get_str(&["status", "uid"]).unwrap_or_default();
    let nickname = state.get_str(&["status", "nickName"]).unwrap_or_default();
    let coin = state.get_i64(super::COIN).unwrap_or(dex.coin);
    dex.coin = coin;
    let result = match action {
        "profileDex" => return Ok(profile(&dex)),
        "getCaptureInfo" => return Ok(capture_info(&dex, args)?),
        "getShopInfo" => return shop_info(&dex, &content()?, now),
        "joinDuel" => npc_duel(&mut dex, &content()?, now, args, &uid, &nickname)?,
        "registerMultiplayerDuel" => {
            let battle_id = id(&args["battleId"])?;
            if dex
                .last_duel_settlement
                .as_ref()
                .is_none_or(|row| row["battleId"] != battle_id)
            {
                dex.pending_duel = Some(PendingDuel {
                    battle_id,
                    mode: integer(args, "modeType")?,
                    unlock_protected: false,
                });
            }
            json!({"code": OK})
        }
        "settleDuel" => settle_duel(&mut dex, args)?,
        "cancelDuel" => {
            if dex
                .pending_duel
                .as_ref()
                .is_some_and(|duel| Some(duel.battle_id) == args["battleId"].as_u64())
            {
                dex.pending_duel = None;
            }
            json!({"code": OK})
        }
        "presetCreatureExchange" => preset_exchange(&mut dex, &content()?, now, args)?,
        "startCapture" => start_capture(&mut dex, &content()?, now, args, &uid)?,
        "endCapture" => end_capture(&mut dex, now, args)?,
        "buyItem" => buy_item(&mut dex, &content()?, now, args)?,
        "useItem" => use_item(&mut dex, &content()?, now, args, &uid)?,
        "claimDailySupply" => daily_supply(&mut dex, &content()?, now)?,
        "deleteCreature" => delete_creatures(&mut dex, args)?,
        "setCreatureLike" => set_like(&mut dex, args)?,
        "setFollowingCreature" => set_following(&mut dex, args)?,
        "setCreatureSquad" => set_squads(&mut dex, &content()?, args)?,
        // Internal progression hook. The caller verifies the gatekeeper win or entrance.
        "unlockArea" => {
            if integer(args, "mapId")? != PROTECTED_MAP {
                return Err(RuleError::bad_request("Unknown ArkDex protected area"));
            }
            dex.protected_unlocked = true;
            json!({ "code": OK, "mapId": PROTECTED_MAP })
        }
        _ => unreachable!(),
    };
    if dex.coin != coin {
        state.set_i64(super::COIN, dex.coin)?;
        state.set_i64(super::SHOP_COIN, dex.coin)?;
    }
    save_dex(state, dex, saved.as_ref())?;
    Ok(result)
}

fn load_dex(saved: Option<&Value>) -> Result<Dex, RuleError> {
    saved
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map(|dex| dex.unwrap_or_default())
        .map_err(|err| RuleError::internal(format!("Invalid ArkDex state: {err}")))
}

fn save_dex(state: &mut PlayerState, dex: Dex, saved: Option<&Value>) -> Result<(), RuleError> {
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
        ("creatureCaptured", dex.captured),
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

pub fn prepare_exchange(
    state: &mut PlayerState,
    package: Option<&Package>,
    args: &Value,
) -> Result<Value, RuleError> {
    let dex = load_dex(state.get(STATE).as_ref())?;
    let outgoing = id(&args["outgoing"])?;
    let creature = dex
        .creatures
        .get(&outgoing)
        .ok_or_else(|| missing_creature(outgoing))?;
    let content = Content::load(package)?;
    let want = args["requirePreset"].as_bool().unwrap_or_default();
    let friends_only = state.get_i64(&["dnExt", "arkhub", "settings", "5"]) == Some(0);
    if want && friends_only && args["isFriend"] != true {
        return Err(RuleError::bad_request("对方仅接受好友交换请求"));
    }
    if creature.liked
        || (want
            && !dex.trade.as_ref().is_some_and(|trade| {
                trade.giving == outgoing
                    && Some(trade.wanting) == args["incoming"]["templateId"].as_i64()
            }))
    {
        return Err(RuleError::bad_request("奇象数据交换条件已变化"));
    }
    let species = dex
        .collection
        .get(&creature.template_id)
        .ok_or_else(|| RuleError::internal("奇象个体缺少图鉴记录"))?;
    let ttl = content.limit("TradeRequestTime")?;
    Ok(json!({"creature": creature, "species": species, "ttl": ttl}))
}

pub fn apply_exchange(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let saved = state.get(STATE);
    let mut dex = load_dex(saved.as_ref())?;
    let mut creature: Creature = serde_json::from_value(args["incoming"]["creature"].clone())
        .map_err(|err| RuleError::internal(err.to_string()))?;
    let mut species: Species = serde_json::from_value(args["incoming"]["species"].clone())
        .map_err(|err| RuleError::internal(err.to_string()))?;
    let mut change = delete_creatures(&mut dex, &json!({"uniqueIds": [args["outgoing"]]}))?;
    dex.sequence = dex
        .sequence
        .checked_add(1)
        .ok_or_else(|| RuleError::internal("奇象编号耗尽"))?;
    creature.unique_id = dex
        .sequence
        .checked_add(INSTANCE_BASE)
        .filter(|id| *id <= MAX_JSON_ID)
        .ok_or_else(|| RuleError::internal("奇象编号耗尽"))?;
    creature.source_uid = super::text(args, "sourceUid", 64)?.to_owned();
    creature.liked = false;
    species.personas = BTreeSet::from([creature.persona]);
    dex.collection
        .entry(creature.template_id)
        .and_modify(|existing| {
            existing.active |= species.active;
            existing.personas.insert(creature.persona);
        })
        .or_insert(species);
    dex.creatures.insert(creature.unique_id, creature.clone());
    change["alteredCreatures"] = json!([creature]);
    change["trade"] = json!(dex.trade);
    save_dex(state, dex, saved.as_ref())?;
    if let Some(package) = package {
        super::update_missions(state, package, Some(now))?;
        super::update_medals(state, package, now)?;
    }
    Ok(change)
}

struct Content<'a> {
    module: Record<'a>,
    items: Record<'a>,
}

impl<'a> Content<'a> {
    fn load(package: Option<&'a Package>) -> Result<Self, RuleError> {
        let load = || {
            let root = package?.root_record("activity_table", "clz_Torappu_ActivityTable")?;
            let activity = super::configuration(package?)?;
            Some(Self {
                module: activity.table("ModuleData")?.table("ArkdexModule")?,
                items: root.table("ArkhubData")?,
            })
        };
        load().ok_or_else(|| RuleError::internal("ArkDex activity content is unavailable"))
    }

    fn limit(&self, key: &str) -> Result<usize, RuleError> {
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

fn rows<'a>(record: Record<'a>, field: &str) -> impl Iterator<Item = Record<'a>> {
    record
        .list(field)
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.table(index)))
}

fn values<'a>(record: Record<'a>, field: &str) -> impl Iterator<Item = Record<'a>> {
    rows(record, field).filter_map(|row| row.table("Value"))
}

fn string_entry<'a>(record: Record<'a>, field: &str, key: &str) -> Option<Record<'a>> {
    rows(record, field).find(|row| row.str("Key") == Some(key))
}

fn int_value<'a>(record: Record<'a>, field: &str, key: i64) -> Option<Record<'a>> {
    rows(record, field)
        .find(|row| row.i64("Key") == Some(key))?
        .table("Value")
}

fn integer(args: &Value, field: &str) -> Result<i64, RuleError> {
    args[field]
        .as_i64()
        .ok_or_else(|| RuleError::bad_request(format!("{field} must be an integer")))
}

fn id(value: &Value) -> Result<u64, RuleError> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .ok_or_else(|| {
            RuleError::bad_request("Creature ID must be an unsigned integer or decimal string")
        })
}

fn array<'a>(args: &'a Value, field: &str) -> Result<&'a [Value], RuleError> {
    args[field]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| RuleError::bad_request(format!("{field} must be an array")))
}

fn count(args: &Value) -> Result<i64, RuleError> {
    let count = args
        .get("count")
        .map_or(Ok(1), |_| integer(args, "count"))?;
    if count <= 0 {
        return Err(RuleError::bad_request("count must be positive"));
    }
    Ok(count)
}

fn missing_creature(id: u64) -> RuleError {
    RuleError::bad_request(format!("ArkDex creature {id} is not owned"))
}

fn game_day(now: i64) -> i64 {
    now.saturating_add(4 * 3600).div_euclid(86_400)
}

fn millis(now: i64) -> i64 {
    now.saturating_mul(1000)
}

fn request_rng(args: &Value, now: i64, sequence: u64, uid: &str) -> Result<SeededRng, RuleError> {
    let seed = match args.get("seed") {
        Some(value) => value
            .as_u64()
            .ok_or_else(|| RuleError::bad_request("seed must be an unsigned integer"))?,
        None => uid
            .bytes()
            .fold(now as u64 ^ sequence.rotate_left(32), |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
            }),
    };
    Ok(SeededRng::new(seed))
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
        "dailyTaskTs": dex.supply_day.map(|day| day * 86_400 - 4 * 3600),
        "items": owned_items(dex),
        "activeLure": dex.active_lure,
        "collection": dex.collection.values().collect::<Vec<_>>(),
        "creatures": dex.creatures.values().collect::<Vec<_>>(),
        "creatureCollected": dex.collection.len(),
        "alterCollected": dex.collection.values().filter(|species| species.alter_of.is_some()).count(),
        "activeCreatureCollected": dex.collection.values().filter(|species| species.active).count(),
        "followingCreatureUniqueId": dex.following_creature_unique_id,
        "squads": dex.squads,
        "trade": dex.trade,
        "protectedUnlocked": dex.protected_unlocked,
    })
}

#[derive(Clone, Copy)]
struct Effect {
    summon: bool,
    rarity: Option<i64>,
    trait_mask: u32,
    uses: i64,
}

fn item_effect(content: &Content<'_>, id: i64) -> Result<Option<Effect>, RuleError> {
    let Some(row) = int_value(content.module, "ItemEffectData", id) else {
        return Ok(None);
    };
    let summon = match row.str("Buff") {
        Some("arkdex_change_creature") => false,
        Some("arkdex_summon_creature" | "arkdex_summon_trait") => true,
        _ => {
            return Err(RuleError::internal(format!(
                "Unknown ArkDex effect for item {id}"
            )))
        }
    };
    let mut effect = Effect {
        summon,
        rarity: None,
        trait_mask: 0,
        uses: 1,
    };
    for pair in rows(row, "Blackboard") {
        match pair.str("Key") {
            Some("count") => effect.uses = pair.f32("Value").unwrap_or_default() as i64,
            Some("trait_mask") => effect.trait_mask = pair.f32("Value").unwrap_or_default() as u32,
            Some("id") => {
                effect.rarity = Some(match pair.str("ValueStr") {
                    Some("pool_item_2") => 1,
                    Some("pool_item_3") => 2,
                    Some("pool_item_4") => 3,
                    _ => {
                        return Err(RuleError::internal(format!(
                            "Unknown ArkDex rarity pool for item {id}"
                        )))
                    }
                });
            }
            _ => {}
        }
    }
    if effect.uses <= 0 || (effect.rarity.is_none() && effect.trait_mask == 0) {
        return Err(RuleError::internal(format!(
            "Incomplete ArkDex effect for item {id}"
        )));
    }
    Ok(Some(effect))
}

fn capture_map(map: i64, unlocked: bool) -> Result<(&'static str, &'static str), RuleError> {
    match map {
        -820616879 => Ok(("密林外沿", "act1arkhub_13")),
        -820813487 => Ok(("晦光林地", "act1arkhub_14")),
        PROTECTED_MAP if unlocked => Ok(("奇生保护区", "act1arkhub_15")),
        PROTECTED_MAP => Err(RuleError::bad_request(
            "The ArkDex protected area is locked",
        )),
        _ => Err(RuleError::bad_request("Unknown ArkDex capture mapId")),
    }
}

fn brief(creature: &Creature) -> Value {
    json!({ "uniqueId": creature.unique_id, "templateId": creature.template_id, "persona": creature.persona })
}

fn battle_info(encounter: &Encounter) -> Value {
    json!({
        "mapId": encounter.map_id, "stageId": encounter.stage_id, "captureType": encounter.capture_type,
        "creatures": encounter.creatures.iter().map(brief).collect::<Vec<_>>(),
    })
}

fn capture_info(dex: &Dex, args: &Value) -> Result<Value, RuleError> {
    let target = args.get("creatureInstId").map(id).transpose()?.unwrap_or(0);
    let Some(encounter) = &dex.encounter else {
        return Ok(
            json!({ "code": if target == 0 { OK } else { 201 }, "battleId": null, "battleInfo": null }),
        );
    };
    if target != 0
        && !encounter
            .creatures
            .iter()
            .any(|creature| creature.unique_id == target)
    {
        return Ok(json!({ "code": 201, "battleId": null, "battleInfo": null }));
    }
    Ok(json!({ "code": OK, "battleId": encounter.battle_id, "battleInfo": battle_info(encounter) }))
}

fn create_encounter(
    dex: &mut Dex,
    content: &Content<'_>,
    args: &Value,
    now: i64,
    uid: &str,
    effect: Option<Effect>,
) -> Result<Option<Encounter>, RuleError> {
    let map_id = integer(args, "mapId")?;
    let (habitat, stage) = capture_map(map_id, dex.protected_unlocked)?;
    let bag_limit = content.limit("ArkdexCreatureBagMaxNum")?;
    let summon = effect.is_some_and(|effect| effect.summon);
    let rarity = effect.and_then(|effect| effect.rarity);
    let definitions: BTreeMap<_, _> = values(content.module, "CreatureData")
        .filter_map(|row| Some((row.i64("CreatureNumId")?, row)))
        .collect();
    if definitions.is_empty() {
        return Err(RuleError::internal("Missing ArkDex creature definitions"));
    }
    let mut pool = Vec::new();
    for (&template_id, row) in &definitions {
        let level = row.i64("Rarity").unwrap_or_default();
        if !(1..=3).contains(&level)
            || (level == 3 && map_id != PROTECTED_MAP && rarity != Some(3))
            || rarity.is_some_and(|rarity| rarity != level)
            || !row
                .str("ObtainApproach")
                .is_some_and(|text| text.contains(habitat))
        {
            continue;
        }
        pool.push((
            template_id,
            level,
            row.bool("UpWeightTagIsShow").unwrap_or_default(),
        ));
    }
    if pool.is_empty() {
        return Ok(None);
    }
    let alter_base: BTreeMap<_, _> = definitions
        .iter()
        .filter_map(|(&base, record)| {
            let alter = record.i64("AlterNumId")?;
            (alter > 0).then_some((alter, base))
        })
        .collect();
    // TraitData keys are bit positions. The first trait is absent in this content
    // revision, but bit zero is present in the official item effect masks.
    let trait_bits = rows(content.module, "TraitData").fold(1_u32, |mask, row| {
        mask | row
            .i64("Key")
            .and_then(|key| u32::try_from(key).ok())
            .and_then(|bit| 1_u32.checked_shl(bit))
            .unwrap_or(0)
    });
    let mask = effect.map_or(0, |effect| effect.trait_mask) & trait_bits;
    let mut rng = request_rng(args, now, dex.sequence, uid)?;
    let count = if summon {
        1
    } else {
        1 + random_index(&mut rng, MAX_ENCOUNTER)
    };
    let mut encounters = Vec::with_capacity(count);
    let mut species = Vec::with_capacity(count);
    for index in 0..count {
        let (template_id, rarity, active) = weighted(
            &mut rng,
            pool.iter().copied().map(|entry| {
                let weight = if entry.1 == 3 { 3 } else { 10 };
                (weight, entry)
            }),
        )
        .ok_or_else(|| RuleError::internal("Empty ArkDex encounter pool"))?;
        let allowed = if index == 0 && mask != 0 {
            mask
        } else {
            trait_bits
        };
        let choices: Vec<_> = (0..32)
            .map(|bit| 1_u32 << bit)
            .filter(|bit| allowed & bit != 0)
            .collect();
        let persona = choices[random_index(&mut rng, choices.len())];
        let unique_id = INSTANCE_BASE
            .checked_add(dex.sequence)
            .filter(|&id| id <= MAX_JSON_ID)
            .ok_or_else(|| RuleError::internal("ArkDex creature ID space exhausted"))?;
        dex.sequence += 1;
        encounters.push(Creature {
            unique_id,
            template_id,
            persona,
            rarity,
            liked: false,
            source_uid: uid.to_owned(),
        });
        species.push(Species {
            template_id,
            rarity,
            alter_of: alter_base.get(&template_id).copied(),
            active,
            personas: BTreeSet::from([persona]),
        });
    }
    Ok(Some(Encounter {
        map_id,
        stage_id: stage.to_owned(),
        capture_type: 1,
        battle_id: None,
        creatures: encounters,
        species,
        uses_lure: effect.is_some_and(|effect| !effect.summon),
        bag_limit,
    }))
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

fn start_capture(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
    uid: &str,
) -> Result<Value, RuleError> {
    let map_id = integer(args, "mapId")?;
    let target = args.get("creatureInstId").map(id).transpose()?.unwrap_or(0);
    capture_map(map_id, dex.protected_unlocked)?;
    if dex.creatures.len() >= content.limit("ArkdexCreatureBagMaxNum")? {
        return Err(RuleError::bad_request("ArkDex creature bag is full (203)"));
    }
    if let Some(encounter) = &dex.encounter {
        if encounter.map_id != map_id
            || (target != 0
                && !encounter
                    .creatures
                    .iter()
                    .any(|creature| creature.unique_id == target))
        {
            return Err(RuleError::bad_request(
                "Another ArkDex encounter is pending",
            ));
        }
    } else {
        if target != 0 {
            return Err(RuleError::bad_request(
                "ArkDex capture target no longer exists (201)",
            ));
        }
        let effect = match &dex.active_lure {
            Some(lure) => Some(
                item_effect(content, lure.item_id)?
                    .filter(|effect| !effect.summon)
                    .ok_or_else(|| {
                        RuleError::internal("Active ArkDex lure has no effect configuration")
                    })?,
            ),
            None => None,
        };
        dex.encounter = create_encounter(dex, content, args, now, uid, effect)?;
    }
    let encounter = dex.encounter.as_mut().ok_or_else(|| {
        RuleError::bad_request("No ArkDex creatures match this area and effect (608)")
    })?;
    let battle_id = encounter.battle_id.get_or_insert_with(|| {
        format!("{uid}:{}:{}", millis(now), encounter.creatures[0].unique_id)
    });
    Ok(json!({ "code": OK, "battleId": battle_id, "battleInfo": battle_info(encounter) }))
}

fn end_capture(dex: &mut Dex, now: i64, args: &Value) -> Result<Value, RuleError> {
    let battle_id = args["battleId"]
        .as_str()
        .ok_or_else(|| RuleError::bad_request("battleId is required"))?;
    let encounter = dex
        .encounter
        .as_ref()
        .filter(|encounter| encounter.battle_id.as_deref() == Some(battle_id))
        .ok_or_else(|| {
            RuleError::bad_request("ArkDex capture battle is missing or already settled")
        })?;
    let complete_state = integer(args, "completeState")?;
    if !(1..=3).contains(&complete_state) {
        return Err(RuleError::bad_request(
            "Unknown ArkDex capture completeState",
        ));
    }
    let captured = args
        .get("captured")
        .map_or(Ok(&[][..]), |_| array(args, "captured"))?;
    if captured.len() > encounter.creatures.len() || (complete_state != 3 && !captured.is_empty()) {
        return Err(RuleError::bad_request("Invalid ArkDex captured slots"));
    }
    let mut slots = BTreeSet::new();
    let mut selected = Vec::new();
    for slot in captured {
        let index = slot
            .as_u64()
            .and_then(|index| usize::try_from(index).ok())
            .filter(|&index| index < encounter.creatures.len())
            .ok_or_else(|| RuleError::bad_request("ArkDex captured slot is out of range"))?;
        if !slots.insert(index) {
            return Err(RuleError::bad_request("Duplicate ArkDex captured slot"));
        }
        selected.push((
            encounter.creatures[index].clone(),
            encounter.species[index].clone(),
        ));
    }
    if dex.creatures.len() + selected.len() > encounter.bag_limit && !selected.is_empty() {
        return Err(RuleError::bad_request("ArkDex creature bag is full (203)"));
    }
    let success = !selected.is_empty();
    if complete_state == 3 && encounter.uses_lure {
        dex.captured = dex.captured.saturating_add(1);
    }
    let mut rewards = Vec::new();
    if success {
        dex.coin = dex
            .coin
            .checked_add(SCAN_REWARD)
            .ok_or_else(|| RuleError::internal("ArkDex coin overflow"))?;
        rewards.push(json!({ "id": GOLD_ID, "count": SCAN_REWARD }));
    }
    if encounter.uses_lure && complete_state != 1 {
        if let Some(lure) = &mut dex.active_lure {
            lure.uses -= 1;
            if lure.uses <= 0 {
                dex.active_lure = None;
            }
        }
    }
    let mut creatures = Vec::with_capacity(selected.len());
    for (creature, species) in selected {
        creatures.push(brief(&creature));
        dex.collection
            .entry(species.template_id)
            .and_modify(|entry| {
                entry.active |= species.active;
                entry.personas.insert(creature.persona);
            })
            .or_insert(species);
        dex.creatures.insert(creature.unique_id, creature);
    }
    dex.encounter = None;
    Ok(
        json!({ "settleInfo": { "isSuccess": success, "endTime": millis(now), "creatures": creatures, "rewards": rewards }, "coin": dex.coin }),
    )
}
