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
const SETTLEMENT_DROP_ITEMS: [i64; 4] = [5004, 5005, 5014, 5015];
const SETTLEMENT_DROP_ONE_IN: usize = 5;
const CAPTURE_STANDARD: u32 = 1;
const CAPTURE_PHEROMONE: u32 = 2;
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
) -> Result<Value, RuleError> {
    match action {
        "profileDex"
        | "getCaptureInfo"
        | "prepareCapture"
        | "prepareGuideCapture"
        | "startCapture"
        | "endCapture"
        | "getShopInfo"
        | "buyItem"
        | "useItem"
        | "claimDailySupply"
        | "claimGuideReward"
        | "deleteCreature"
        | "setCreatureLike"
        | "setFollowingCreature"
        | "setCreatureSquad"
        | "joinDuel"
        | "settleMultiplayerDuel"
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
    let result = match action {
        "profileDex" => return Ok(profile(&dex)),
        "getCaptureInfo" => {
            if args.get("pheromone").is_some() {
                return Ok(pheromone_info(&dex, &content()?, now, args)?);
            }
            return Ok(capture_info(&dex, args)?);
        }
        "getShopInfo" => return shop_info(&dex, &content()?, now),
        "joinDuel" => {
            let mut result = join_duel(&mut dex, &content()?, now, args, &uid, &nickname)?;
            if result["code"] == OK {
                let player = &mut result["players"][0];
                player["nickNumber"] = state.get(&["status", "nickNumber"]).unwrap_or_default();
                player["level"] = json!(state.get_i64(&["status", "level"]).unwrap_or(1));
                player["avatar"] = state.get(&["status", "avatar"]).unwrap_or_default();
                player["outlook"] = state.get(super::HUB).unwrap_or_default();
            }
            result
        }
        "settleDuel" | "settleMultiplayerDuel" => {
            let (mut result, npc_battle_id) = settle_duel(
                &mut dex,
                &content()?,
                args,
                action == "settleMultiplayerDuel",
                &uid,
            )?;
            if let Some(npc_battle_id) = npc_battle_id {
                if let Some(package) = package {
                    if let Some(id) = super::grant_npc_duel_pixel(state, package, npc_battle_id)? {
                        result["npcPixelArt"] = json!(id);
                    }
                }
                if let Some(flag) = result["unlockedGuide"].as_str() {
                    let path = ["dnExt", "arkhub", "guideFlags", flag];
                    if state.get_i64(&path).unwrap_or_default() == 0 {
                        state.set_i64(&path, 1)?;
                    } else {
                        result["unlockedGuide"] = Value::Null;
                    }
                }
                dex.last_duel_settlement = Some(result.clone());
            }
            result
        }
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
        "prepareCapture" => prepare_capture(&mut dex, &content()?, now, args, &uid, false)?,
        "prepareGuideCapture" => {
            let flag = ["dnExt", "arkhub", "guideFlags", "capture_catch_guide_02"];
            if args["mapId"] != -820616879 || state.get_i64(&flag).unwrap_or_default() != 0 {
                return Err(RuleError::bad_request("奇象捕捉引导未开放"));
            }
            prepare_capture(&mut dex, &content()?, now, args, &uid, true)?
        }
        "startCapture" => start_capture(&mut dex, &content()?, now, args, &uid)?,
        "endCapture" => {
            let capture_guide = dex
                .encounter
                .as_ref()
                .is_some_and(|encounter| encounter.guide);
            let mut result = end_capture(&mut dex, &content()?, now, args, &uid)?;
            let path = ["dnExt", "arkhub", "guideFlags", "capture_catch_guide_02"];
            if capture_guide
                && result["settleInfo"]["isSuccess"] == true
                && state.get_i64(&path).unwrap_or_default() == 0
            {
                state.set_i64(&path, 1)?;
                result["captureGuide"] = json!(1);
            }
            result
        }
        "buyItem" => buy_item(&mut dex, &content()?, now, args)?,
        "useItem" => use_item(&mut dex, &content()?, now, args, &uid)?,
        "claimDailySupply" => daily_supply(&mut dex, &content()?, now)?,
        "claimGuideReward" => {
            let (reward, flag, flag_value) = match args["rewardId"].as_str() {
                Some("reward_guide_01") => ("reward_guide_01", "capture_catch_guide_02", 2),
                Some("reward_guide_02") if now >= super::PHASE_TWO => {
                    ("reward_guide_02", "capture_update_guide", 1)
                }
                _ => return Err(RuleError::bad_request("奇象巡展引导奖励未开放")),
            };
            let claimed = ["dnExt", "arkhub", "claimedRewards", reward];
            if state.get(&claimed).is_some() {
                return Ok(
                    json!({"code": OK, "coin": dex.coin, "claimed": false, "itemChanges": []}),
                );
            }
            let path = ["dnExt", "arkhub", "guideFlags", flag];
            let introduction = ["dnExt", "arkhub", "guideFlags", "capture_catch_guide_01"];
            let capture = ["dnExt", "arkhub", "guideFlags", "capture_catch_guide_02"];
            let capture_status = state.get_i64(&capture).unwrap_or_default();
            if (reward == "reward_guide_01" && capture_status == 0)
                || (reward == "reward_guide_02"
                    && (capture_status == 0
                        || state.get_i64(&introduction).unwrap_or_default() == 0))
            {
                return Err(RuleError::bad_request("奇象巡展引导尚未完成"));
            }
            let (rewards, item_changes) = content()?.grant_configured_reward(&mut dex, reward)?;
            state.set_value(&claimed, json!(true))?;
            state.set_i64(&path, flag_value)?;
            if reward == "reward_guide_01" && state.get_i64(&introduction) == Some(1) {
                state.set_i64(&introduction, 2)?;
            }
            json!({"code": OK, "coin": dex.coin, "claimed": true, "itemChanges": item_changes, "rewards": rewards})
        }
        "deleteCreature" => delete_creatures(&mut dex, args)?,
        "setCreatureLike" => set_like(&mut dex, args)?,
        "setFollowingCreature" => set_following(&mut dex, args)?,
        "setCreatureSquad" => set_squads(&mut dex, &content()?, args)?,
        _ => unreachable!(),
    };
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
    species.active = now >= super::PHASE_TWO
        && int_value(
            Content::load(package)?.module,
            "CreatureData",
            creature.template_id,
        )
        .and_then(|row| row.bool("UpWeightTagIsShow"))
        .unwrap_or_default();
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
        super::update_missions(state, package, now)?;
        super::update_medals(state, package, now)?;
    }
    Ok(change)
}

pub(super) struct Content<'a> {
    activity: Record<'a>,
    module: Record<'a>,
    items: Record<'a>,
}

impl<'a> Content<'a> {
    pub(super) fn load(package: Option<&'a Package>) -> Result<Self, RuleError> {
        let load = || {
            let root = package?.root_record("activity_table", "clz_Torappu_ActivityTable")?;
            let activity = super::configuration(package?)?;
            Some(Self {
                activity,
                module: activity.table("ModuleData")?.table("ArkdexModule")?,
                items: root.table("ArkhubData")?,
            })
        };
        load().ok_or_else(|| RuleError::internal("ArkDex activity content is unavailable"))
    }

    pub(super) fn limit(&self, key: &str) -> Result<usize, RuleError> {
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

    fn grant_settlement_rewards(
        &self,
        dex: &mut Dex,
        coin: i64,
        drop_seed: Option<u64>,
    ) -> Result<(Vec<Value>, Vec<Value>), RuleError> {
        if coin == 0 {
            return Ok((Vec::new(), Vec::new()));
        }
        dex.coin = dex
            .coin
            .checked_add(coin)
            .ok_or_else(|| RuleError::internal("ArkDex coin overflow"))?;
        let mut rewards = vec![json!({"id": GOLD_ID, "count": coin})];
        let mut changes = Vec::new();
        if let Some((id, count)) = drop_seed.and_then(|seed| self.roll_settlement_item(dex, seed)) {
            dex.items.insert(id, count);
            rewards.push(json!({"id": id, "count": 1}));
            changes.push(json!({"itemId": id, "count": count}));
        }
        Ok((rewards, changes))
    }

    fn roll_settlement_item(&self, dex: &Dex, seed: u64) -> Option<(i64, i64)> {
        let mut rng = SeededRng::new(seed);
        if random_index(&mut rng, SETTLEMENT_DROP_ONE_IN) != 0 {
            return None;
        }
        // 国服奖池待取证。本地池使用活动内容包中的常规诱引剂和信息素。
        let candidates = SETTLEMENT_DROP_ITEMS
            .into_iter()
            .filter_map(|id| {
                let item = self
                    .item(id)
                    .filter(|item| item.i64("ItemType") == Some(3))?;
                let limit = item.i64("StackLimit")?;
                let count = dex.items.get(&id).copied().unwrap_or_default();
                (count < limit).then(|| (id, count + 1))
            })
            .collect::<Vec<_>>();
        candidates
            .get(random_index(&mut rng, candidates.len()))
            .copied()
    }

    fn grant_configured_reward(
        &self,
        dex: &mut Dex,
        reward: &str,
    ) -> Result<(Vec<Value>, Vec<Value>), RuleError> {
        let row = string_entry(self.activity, "RewardDataDict", reward)
            .and_then(|entry| entry.table("Value"))
            .ok_or_else(|| RuleError::internal(format!("缺少奇象巡展奖励 {reward}")))?;
        let mut rewards = Vec::new();
        let mut changes = Vec::new();
        for item in rows(row, "ItemList") {
            let item_type = item.i64("ItemType").unwrap_or_default();
            let count = item
                .i64("Count")
                .filter(|&count| count > 0)
                .ok_or_else(|| RuleError::internal(format!("奇象巡展奖励数量无效 {reward}")))?;
            let definition = item
                .str("ItemId")
                .and_then(|id| string_entry(self.items, "ItemData", id))
                .and_then(|entry| entry.table("Value"))
                .filter(|row| row.i64("ItemType") == Some(item_type))
                .ok_or_else(|| RuleError::internal(format!("奇象巡展奖励物品无效 {reward}")))?;
            let id = definition.i64("ItemNumId").unwrap_or_default();
            let limit = definition
                .i64("StackLimit")
                .filter(|&limit| limit > 0)
                .ok_or_else(|| RuleError::internal(format!("奇象巡展奖励上限无效 {id}")))?;
            let granted = match item_type {
                2 if id == GOLD_ID => {
                    let old = dex.coin;
                    dex.coin = old.max(old.saturating_add(count).min(limit));
                    dex.coin - old
                }
                3 if id > 0 => {
                    let current = dex.items.entry(id).or_default();
                    let old = *current;
                    *current = old.max(old.saturating_add(count).min(limit));
                    if *current > old {
                        changes.push(json!({"itemId": id, "count": *current}));
                    }
                    *current - old
                }
                _ => {
                    return Err(RuleError::internal(format!(
                        "奇象巡展奖励类型无效 {reward}"
                    )))
                }
            };
            if granted > 0 {
                rewards.push(json!({"id": id, "count": granted}));
            }
        }
        Ok((rewards, changes))
    }
}

fn rows<'a>(record: Record<'a>, field: &str) -> impl Iterator<Item = Record<'a>> + Clone {
    record
        .list(field)
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.table(index)))
}

fn values<'a>(record: Record<'a>, field: &str) -> impl Iterator<Item = Record<'a>> + Clone {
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
        None => player_seed(uid, now as u64 ^ sequence.rotate_left(32)),
    };
    Ok(SeededRng::new(seed))
}

fn player_seed(uid: &str, seed: u64) -> u64 {
    uid.bytes().fold(seed, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    })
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

#[derive(Clone, Copy)]
struct Effect {
    summon: bool,
    rarity: Option<i64>,
    alter_only: bool,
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
        alter_only: false,
        trait_mask: 0,
        uses: 1,
    };
    for pair in rows(row, "Blackboard") {
        match pair.str("Key") {
            Some("count") => effect.uses = pair.f32("Value").unwrap_or_default() as i64,
            Some("trait_mask") => effect.trait_mask = pair.f32("Value").unwrap_or_default() as u32,
            Some("id") => match pair.str("ValueStr") {
                Some("pool_item_2") => effect.rarity = Some(1),
                Some("pool_item_3") => effect.rarity = Some(2),
                Some("pool_item_4") => effect.rarity = Some(3),
                Some("pool_item_alter") => effect.alter_only = true,
                _ => {
                    return Err(RuleError::internal(format!(
                        "Unknown ArkDex rarity pool for item {id}"
                    )))
                }
            },
            _ => {}
        }
    }
    if effect.uses <= 0 || (effect.rarity.is_none() && !effect.alter_only && effect.trait_mask == 0)
    {
        return Err(RuleError::internal(format!(
            "Incomplete ArkDex effect for item {id}"
        )));
    }
    Ok(Some(effect))
}

fn capture_map(map: i64) -> Result<(&'static str, &'static str), RuleError> {
    match map {
        -820616879 => Ok(("密林外沿", "act1arkhub_13")),
        -820813487 => Ok(("晦光林地", "act1arkhub_14")),
        PROTECTED_MAP => Ok(("奇生保护区", "act1arkhub_15")),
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

fn requested_pheromone(dex: &Dex, now: i64, args: &Value) -> Result<Option<Pheromone>, RuleError> {
    let pheromone = serde_json::from_value::<Pheromone>(args["pheromone"].clone())
        .map_err(|_| RuleError::bad_request("奇象信息素目标无效"))?;
    if pheromone.id == 0
        || pheromone.id > MAX_JSON_ID
        || pheromone.id != id(&args["creatureInstId"])?
        || pheromone.map_id != integer(args, "mapId")?
    {
        return Err(RuleError::bad_request("奇象信息素目标与场景不匹配"));
    }
    if pheromone.expires_at <= now {
        return Ok(None);
    }
    if dex.scanned_pheromones.contains_key(&pheromone.id) {
        return Ok(None);
    }
    Ok(Some(pheromone))
}

fn pheromone_info(
    dex: &Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let Some(pheromone) = requested_pheromone(dex, now, args)? else {
        return Ok(json!({"code": 201}));
    };
    let (_, stage) = capture_map(pheromone.map_id)?;
    if int_value(content.module, "CreatureData", pheromone.template_id).is_none() {
        return Err(RuleError::internal("信息素奇象生物缺少内容包定义"));
    }
    Ok(json!({"code": OK, "battleInfo": {
        "stageId": stage, "captureType": CAPTURE_PHEROMONE, "creatures": [{
            "uniqueId": pheromone.id, "templateId": pheromone.template_id, "persona": pheromone.persona,
        }],
    }}))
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
    let (habitat, stage) = capture_map(map_id)?;
    let bag_limit = content.limit("ArkdexCreatureBagMaxNum")?;
    let summon = effect.is_some_and(|effect| effect.summon);
    let rarity = effect.and_then(|effect| effect.rarity);
    let alter_only = effect.is_some_and(|effect| effect.alter_only);
    let definitions: BTreeMap<_, _> = values(content.module, "CreatureData")
        .filter_map(|row| Some((row.i64("CreatureNumId")?, row)))
        .collect();
    if definitions.is_empty() {
        return Err(RuleError::internal("Missing ArkDex creature definitions"));
    }
    let alter_base: BTreeMap<_, _> = definitions
        .iter()
        .filter_map(|(&base, record)| {
            let alter = record.i64("AlterNumId")?;
            (alter > 0).then_some((alter, base))
        })
        .collect();
    let mut pool = Vec::new();
    for (&template_id, row) in &definitions {
        let level = row.i64("Rarity").unwrap_or_default();
        if !(1..=3).contains(&level)
            || (level == 3 && map_id != PROTECTED_MAP && rarity != Some(3) && !alter_only)
            || rarity.is_some_and(|rarity| rarity != level)
            || (alter_only && !alter_base.contains_key(&template_id))
            || !row
                .str("ObtainApproach")
                .is_some_and(|text| text.contains(habitat))
        {
            continue;
        }
        pool.push((
            template_id,
            level,
            now >= super::PHASE_TWO && row.bool("UpWeightTagIsShow").unwrap_or_default(),
        ));
    }
    if pool.is_empty() {
        return Ok(None);
    }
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
                let base_weight = if entry.1 == 3 { 3 } else { 10 };
                // 国服内容表有活动频繁标记，倍率由网关控制。私服对这些种类加倍。
                let weight = if entry.2 {
                    2 * base_weight
                } else {
                    base_weight
                };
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
        area_id: args["areaId"].as_i64(),
        guide: false,
        stage_id: stage.to_owned(),
        capture_type: if summon {
            CAPTURE_PHEROMONE
        } else {
            CAPTURE_STANDARD
        },
        battle_id: None,
        creatures: encounters,
        species,
        uses_lure: effect.is_some_and(|effect| !effect.summon),
        bag_limit,
        pheromone: None,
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
    capture_map(map_id)?;
    if dex.creatures.len() >= content.limit("ArkdexCreatureBagMaxNum")? {
        return Ok(json!({"code": 203}));
    }
    if dex.encounter.as_ref().is_some_and(|encounter| {
        encounter.battle_id.is_none()
            && (args.get("pheromone").is_some() || (target == 0 && encounter.map_id != map_id))
    }) {
        dex.encounter = None;
    }
    if let Some(encounter) = &dex.encounter {
        if encounter.map_id != map_id
            || (target != 0
                && encounter
                    .pheromone
                    .as_ref()
                    .is_none_or(|spawn| spawn.id != target)
                && !encounter
                    .creatures
                    .iter()
                    .any(|creature| creature.unique_id == target))
        {
            return Err(RuleError::bad_request(
                "Another ArkDex encounter is pending",
            ));
        }
    } else if args.get("pheromone").is_some() {
        let Some(pheromone) = requested_pheromone(dex, now, args)? else {
            return Ok(json!({"code": 201}));
        };
        dex.encounter = Some(start_pheromone_capture(dex, content, now, uid, pheromone)?);
    } else {
        if target != 0 {
            return Err(RuleError::bad_request(
                "ArkDex capture target no longer exists (201)",
            ));
        }
        let effect = lure_effect(dex, content)?;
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

fn prepare_capture(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
    uid: &str,
    guide: bool,
) -> Result<Value, RuleError> {
    let map_id = integer(args, "mapId")?;
    capture_map(map_id)?;
    let area_id = args
        .get("areaId")
        .map(|_| integer(args, "areaId"))
        .transpose()?;
    if area_id.is_some_and(|id| int_value(content.module, "CaptureAreaData", id).is_none()) {
        return Err(RuleError::bad_request("奇象生息区域未配置"));
    }
    if dex.creatures.len() >= content.limit("ArkdexCreatureBagMaxNum")? {
        return Ok(json!({"code": 203}));
    }
    if let Some(encounter) = &dex.encounter {
        if encounter.battle_id.is_some() {
            return Ok(json!({"code": 506}));
        }
        if encounter.map_id == map_id
            && encounter.capture_type == CAPTURE_STANDARD
            && ((encounter.guide && !guide)
                || (encounter.guide == guide && encounter.area_id == area_id))
        {
            return Ok(json!({"code": OK, "battleInfo": battle_info(encounter)}));
        }
    }
    let effect = if guide {
        None
    } else {
        lure_effect(dex, content)?
    };
    dex.encounter = create_encounter(dex, content, args, now, uid, effect)?;
    Ok(match &mut dex.encounter {
        Some(encounter) => {
            encounter.guide = guide;
            json!({"code": OK, "battleInfo": battle_info(encounter)})
        }
        None => json!({"code": 608}),
    })
}

fn lure_effect(dex: &Dex, content: &Content<'_>) -> Result<Option<Effect>, RuleError> {
    dex.active_lure
        .as_ref()
        .map(|lure| {
            item_effect(content, lure.item_id)?
                .filter(|effect| !effect.summon)
                .ok_or_else(|| RuleError::internal("生效的奇象诱引剂缺少内容包定义"))
        })
        .transpose()
}

fn start_pheromone_capture(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    uid: &str,
    pheromone: Pheromone,
) -> Result<Encounter, RuleError> {
    let (_, stage) = capture_map(pheromone.map_id)?;
    let template_id = pheromone.template_id;
    let row = int_value(content.module, "CreatureData", template_id)
        .ok_or_else(|| RuleError::internal("信息素奇象生物缺少内容包定义"))?;
    let persona = pheromone.persona;
    let rarity = row.i64("Rarity").unwrap_or_default();
    let unique_id = INSTANCE_BASE
        .checked_add(dex.sequence)
        .filter(|&id| id <= MAX_JSON_ID)
        .ok_or_else(|| RuleError::internal("奇象编号耗尽"))?;
    dex.sequence += 1;
    Ok(Encounter {
        map_id: pheromone.map_id,
        area_id: None,
        guide: false,
        stage_id: stage.to_owned(),
        capture_type: CAPTURE_PHEROMONE,
        battle_id: None,
        creatures: vec![Creature {
            unique_id,
            template_id,
            persona,
            rarity,
            liked: false,
            source_uid: uid.to_owned(),
        }],
        species: vec![Species {
            template_id,
            rarity,
            alter_of: values(content.module, "CreatureData")
                .find(|base| base.i64("AlterNumId") == Some(template_id))
                .and_then(|base| base.i64("CreatureNumId")),
            active: now >= super::PHASE_TWO && row.bool("UpWeightTagIsShow").unwrap_or_default(),
            personas: BTreeSet::from([persona]),
        }],
        uses_lure: false,
        bag_limit: content.limit("ArkdexCreatureBagMaxNum")?,
        pheromone: Some(pheromone),
    })
}

fn end_capture(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
    uid: &str,
) -> Result<Value, RuleError> {
    let battle_id = args["battleId"]
        .as_str()
        .ok_or_else(|| RuleError::bad_request("battleId is required"))?;
    let complete_state = integer(args, "completeState")?;
    let captured = args
        .get("captured")
        .map_or(Ok(&[][..]), |_| array(args, "captured"))?;
    if battle_id.is_empty()
        && complete_state == 1
        && captured.is_empty()
        && dex
            .encounter
            .as_ref()
            .is_none_or(|encounter| encounter.battle_id.is_none())
    {
        dex.encounter = None;
        return Ok(json!({
            "settleInfo": { "isSuccess": false, "endTime": millis(now), "creatures": [], "rewards": [] },
            "coin": dex.coin,
        }));
    }
    let encounter = dex
        .encounter
        .as_ref()
        .filter(|encounter| encounter.battle_id.as_deref() == Some(battle_id))
        .ok_or_else(|| {
            RuleError::bad_request("ArkDex capture battle is missing or already settled")
        })?;
    if !(1..=3).contains(&complete_state) {
        return Err(RuleError::bad_request(
            "Unknown ArkDex capture completeState",
        ));
    }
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
    if success && encounter.capture_type == CAPTURE_PHEROMONE {
        dex.pheromone_scans = dex.pheromone_scans.saturating_add(1);
        if let Some(pheromone) = &encounter.pheromone {
            dex.scanned_pheromones.retain(|_, expiry| *expiry > now);
            if pheromone.expires_at > now {
                dex.scanned_pheromones
                    .insert(pheromone.id, pheromone.expires_at);
            }
        }
    }
    let drop_seed = encounter
        .creatures
        .first()
        .map(|creature| player_seed(uid, creature.unique_id ^ u64::from_le_bytes(*b"capture!")));
    let consume_lure = encounter.uses_lure && success;
    let (rewards, item_changes) =
        content.grant_settlement_rewards(dex, if success { SCAN_REWARD } else { 0 }, drop_seed)?;
    let mut removed_lure = None;
    if consume_lure {
        if let Some(lure) = &mut dex.active_lure {
            lure.uses -= 1;
            if lure.uses <= 0 {
                removed_lure = Some(lure.item_id);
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
        json!({ "settleInfo": { "isSuccess": success, "endTime": millis(now), "creatures": creatures, "rewards": rewards },
            "coin": dex.coin, "itemChanges": item_changes, "activeLure": dex.active_lure, "removedLureId": removed_lure }),
    )
}
