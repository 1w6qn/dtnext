//! 黑流树海 2.7.91 分队的局内补充规则；各阶段调用方负责候选态提交与 WAL。
//!
//! 开局赠品/替换继续由 run、scrap、training_effects 处理；指挥、矛头和「时光之末」沿用
//! battle、blackstream_battle；文明开化沿用 blackstream；开拓者、多边贸易沿用
//! scrap；团结阵线的免费刷新沿用 mercenary。此处只补这些路径未覆盖的效果。

use std::collections::BTreeSet;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Map, Value, json};

use super::super::blackstream_mechanics::has_relic;
use super::super::recruit_effects::HopeProfession;
use super::super::{
    RLV2_DETAILS, RLV2_TABLE, RelicBuff, add_property_i64, item_pool, pick_n, relic_buffs,
    rng_below, rng_chance, seed,
};
use crate::RuleError;
use crate::char_growth::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use crate::char_ops::{CHARACTER_TABLE, CHARS_CONTAINER};
use crate::ext::{ext_get, ext_get_i64, ext_set, ext_set_i64};
use crate::workshop_synth::SeededRng;

const THEME: &str = "rogue_6";
const RIVER_RITE: &str = "rogue_6_relic_fight_22";
const GEOLOGY_NOTES: &str = "rogue_6_relic_cargo_14";
const TREAD: &str = "rogue_6_relic_cargo_20";
const CHESSBOX: &str = "rogue_6_relic_cargo_22";
const FAILURE_RELIC: &str = "rogue_6_relic_fight_29";
const TREAD_BAND: &str = "rogue_6_band_24";
const BAND_DIRECT: &str = "UPGRADE_BUFF";
const TICKET_DIRECT: &str = "UPGRADE_BONUS";

pub(in crate::rlv2) const DIRECT_RECRUITS_USED: &[&str] = &["rlv2", "run", "bandDirectRecruitsUsed"];
const GEOLOGY_NODE_TYPES: &[&str] = &["rlv2", "run", "bandGeologyNodeTypes"];

fn entered_path(map_key: &str) -> [&str; 4] {
    ["rlv2", "run", "bandZoneEntries", map_key]
}

fn reveal_paid_path(zone_id: &str) -> [&str; 4] {
    ["rlv2", "run", "bandZoneRevealPaid", zone_id]
}

fn is_rl06(current: &Value) -> bool {
    current.pointer("/game/theme").and_then(Value::as_str) == Some(THEME)
}

fn held_buffs(pkg: &Package, current: &Value, id: &str) -> Vec<RelicBuff> {
    if is_rl06(current) && has_relic(current, id) {
        relic_buffs(pkg, THEME, id).unwrap_or_default()
    } else {
        Vec::new()
    }
}

pub(in crate::rlv2) struct RecruitEffects {
    buffs: Vec<RelicBuff>,
    direct_recruits_used: i64,
}

/// 招募券和助战列表各加载一次；希望、进阶与直升复用同一分队快照。
pub(in crate::rlv2) fn recruit_effect(
    pkg: &Package,
    current: &Value,
    direct_recruits_used: i64,
) -> RecruitEffects {
    let buffs = if is_rl06(current) {
        (8..=14)
            .map(|n| format!("rogue_6_band_{n}"))
            .find(|id| has_relic(current, id))
            .and_then(|id| relic_buffs(pkg, THEME, &id))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    RecruitEffects {
        buffs,
        direct_recruits_used: direct_recruits_used.max(0),
    }
}

fn buff_text<'a>(buff: &'a RelicBuff, name: &str) -> Option<&'a str> {
    buff.entries
        .iter()
        .find(|(key, _, _)| key == name)?
        .2
        .as_deref()
}

fn text_contains(buff: &RelicBuff, name: &str, value: &str) -> bool {
    buff_text(buff, name).is_some_and(|list| list.split(',').any(|item| item.trim() == value))
}

fn applies_to_char(pkg: &Package, buff: &RelicBuff, char: &Record<'_>) -> bool {
    let rarity = char
        .i64("Rarity")
        .and_then(|v| pkg.enum_name("enum__Torappu_RarityRank", v));
    if !rarity.is_some_and(|rarity| text_contains(buff, "rarity", rarity)) {
        return false;
    }
    if buff_text(buff, "sub_profession").is_some() {
        return char
            .str("SubProfessionId")
            .is_some_and(|id| text_contains(buff, "sub_profession", id));
    }
    char.i64("Profession")
        .and_then(|v| pkg.enum_name("enum__Torappu_ProfessionCategory", v))
        .is_some_and(|profession| text_contains(buff, "profession", profession))
}

impl RecruitEffects {
    /// 返回有符号增量；与难度、培训等希望修正汇总后再下限钳位。
    pub(in crate::rlv2) fn hope_delta(
        &self, pkg: &Package, char_id: &str, alternative_professions: &[HopeProfession<'_>],
        best_profession_only: bool, upgrading: bool,
    ) -> i64 {
        if self.buffs.is_empty() {
            return 0;
        }
        let Some(char) = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) else {
            return 0;
        };
        let deltas = self.buffs
            .iter()
            .filter(|buff| {
                matches!(
                    (upgrading, buff.key.as_str()),
                    (false, "recruit_cost" | "recruit_cost_sub_profession")
                        | (true, "upgrade_cost" | "upgrade_cost_sub_profession")
                ) && (applies_to_char(pkg, buff, &char)
                    || (buff.num("delta").is_some_and(|delta| delta < 0.)
                        && char.i64("Rarity").and_then(|v| pkg.enum_name("enum__Torappu_RarityRank", v))
                            .is_some_and(|rarity| text_contains(buff, "rarity", rarity))
                        && alternative_professions.iter().any(|form| {
                            if buff_text(buff, "sub_profession").is_some() {
                                form.sub_profession.as_deref()
                                    .is_some_and(|id| text_contains(buff, "sub_profession", id))
                            } else {
                                form.profession.is_some_and(|id| text_contains(buff, "profession", id))
                            }
                        })))
            })
            .filter_map(|buff| buff.num("delta").map(|delta| delta as i64))
            ;
        if best_profession_only {
            let (sum, best) = deltas.fold((0_i64, 0_i64), |(sum, best), delta| {
                if delta < 0 { (sum, best.min(delta)) } else { (sum.saturating_add(delta), best) }
            });
            sum.saturating_add(best)
        } else {
            deltas.sum()
        }
    }

    fn directs(&self, pkg: &Package, candidate: &Value) -> bool {
        if candidate["isUpgrade"].as_bool() == Some(true)
            || !matches!(
                candidate["type"].as_str(),
                Some("NORMAL" | "THIRD_LOW" | BAND_DIRECT | TICKET_DIRECT)
            )
        {
            return false;
        }
        let Some(buff) = self.buffs.iter().find(|buff| {
            buff.key == "limited_direct_upgrade"
                && self.direct_recruits_used < buff.num("limit").unwrap_or_default() as i64
                && buff.num("count").unwrap_or_default() > 0.
                && buff.num("pr") == Some(1.)
        }) else {
            return false;
        };
        candidate["charId"]
            .as_str()
            .and_then(|id| pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id))
            .is_some_and(|char| applies_to_char(pkg, buff, &char))
    }

    /// 为普通自有候选投影直升；在临时候选的类型确定之后调用，且不超过账号养成。
    pub(in crate::rlv2) fn project_direct_recruit(
        &self,
        pkg: &Package,
        source: &Value,
        candidate: &mut Value,
    ) {
        if source["charId"] != candidate["charId"] || !self.directs(pkg, candidate) {
            return;
        }
        super::super::recruit::project_direct_upgrade(source, candidate);
        if candidate["type"].as_str() != Some(TICKET_DIRECT) {
            candidate["type"] = json!(BAND_DIRECT);
        }
    }

    /// 允许先打开多张券，但后结算的候选不能沿用已被其他券消耗的分队直升。
    /// 仅撤销分队标记，不影响招募券自身的直升。
    pub(in crate::rlv2) fn reconcile_direct_recruit(
        &self,
        pkg: &Package,
        source: &Value,
        candidate: &mut Value,
    ) {
        if candidate["type"].as_str() != Some(BAND_DIRECT)
            || source["charId"] != candidate["charId"]
            || self.directs(pkg, candidate)
        {
            return;
        }
        let Some(rarity) = source["charId"]
            .as_str()
            .and_then(|id| pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id))
            .and_then(|char| char.i64("Rarity"))
        else {
            return;
        };
        let max_levels = pkg
            .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
            .and_then(|record| record.int_lists("MaxLevel"))
            .unwrap_or_default();
        let baseline = super::super::recruit::build_recruit_candidate(source, 0, rarity, 0, &max_levels);
        for field in [
            "type",
            "evolvePhase",
            "level",
            "exp",
            "upgradeLimited",
            "upgradePhase",
        ] {
            candidate[field] = baseline[field].clone();
        }
    }

    /// 招募成功后才能使用；同队职业共用次数，进阶、助战、临时招募不扣。
    pub(in crate::rlv2) fn consume_direct_recruit(&self, pkg: &Package, candidate: &Value) -> bool {
        self.directs(pkg, candidate)
    }

    /// 只替换内容包指定的货架池，不改战斗掉券或其他货架。
    pub(in crate::rlv2) fn shop_slot_pool(&self, original: &str) -> Option<&str> {
        self.buffs
            .iter()
            .filter(|buff| buff.key == "change_shop_slot_pool")
            .filter_map(|buff| buff_text(buff, "mapping")?.split_once(':'))
            .find_map(|(slot, replacement)| (slot == original).then_some(replacement))
    }
}

/// 未配服务端命名池时的保守货架候选：只使用该组在包内存在的常规双职业券。
pub(in crate::rlv2) fn tactical_shop_ticket(detail: &Record<'_>, pool: &str) -> Option<String> {
    let group = pool.strip_prefix("pool_recruit_double_")?;
    if !matches!(group, "1" | "2" | "3" | "4") {
        return None;
    }
    let id = format!("rogue_6_recruit_ticket_double_{group}");
    super::super::scrap::row(detail, "RecruitTickets", &id)?;
    Some(id)
}

/// PRTS r450683：常规作战基础指挥经验和源石锭与区域/类型有关，不随击杀数波动。
pub(in crate::rlv2) fn battle_base_rewards(
    stage: &str,
    floor: i64,
    kind: i64,
    hunt: bool,
) -> Option<(i64, i64)> {
    let special = match stage {
        "ro6_t_1" => (10, 2),
        "ro6_t_2" => (12, 2),
        "ro6_t_3" => (13, 2),
        "ro6_e_t_3" => (24, 3),
        "ro6_t_4" => (25, 3),
        "ro6_e_t_4" => (36, 3),
        "ro6_t_5" => (25, 4),
        "ro6_e_t_5" => (36, 8),
        "ro6_t_6" => (10, 4),
        "ro6_t_7" => (15, 5),
        "ro6_t_8" | "ro6_t_8_b" | "ro6_t_8_c" => (15, 3),
        "ro6_t_9" | "ro6_t_9_b" | "ro6_t_9_c" => (18, 5),
        "ro6_t_10" => (25, 5),
        "ro6_t_11" => (30, 5),
        "ro6_t_13" | "ro6_t_14" | "ro6_t_15" | "ro6_t_16" | "ro6_c_5" | "ro6_c_6" | "ro6_c_7"
        | "ro6_c_9" => (30, 3),
        "ro6_duel_1" => (13, 3),
        "ro6_duel_2" => (18, 3),
        _ => (0, 0),
    };
    if special != (0, 0) {
        return Some(special);
    }
    if hunt || kind == 4 {
        return match floor {
            3 => Some((32, 5)),
            5 => Some((50, 8)),
            6.. => Some((70, 8)),
            _ => None,
        };
    }
    match (floor, kind) {
        (1, 1) => Some((10, 1)),
        (2, 1) => Some((12, 2)),
        (3, 1) => Some((13, 2)),
        (4, 1) => Some((15, 2)),
        (5, 1) => Some((20, 2)),
        (6.., 1) => Some((20, 5)),
        (1, 2) => Some((12, 2)),
        (2, 2) => Some((18, 2)),
        (3, 2) => Some((25, 3)),
        (4, 2) => Some((30, 3)),
        (5.., 2) => Some((36, 5)),
        _ => None,
    }
}

pub(in crate::rlv2) fn ordinary_battle_rewards(
    detail: &Record<'_>,
    stage: &str,
    gold: i64,
    now: i64,
    battle_id: &str,
    rewards: &mut Vec<Value>,
) {
    let mut add = |id: &str, count: i64| {
        let index = rewards.len();
        rewards.push(json!({"index":index,"done":0,"items":[{"id":id,"count":count,"sub":0}]}));
    };
    if gold > 0 {
        add("rogue_6_gold", gold);
    }
    if stage.starts_with("ro6_duel_") {
        return;
    }
    let mut rng = SeededRng::new(seed(now, THEME, &format!("battle-ticket|{battle_id}")));
    let tickets: Vec<_> = item_pool(detail, THEME, "ticket")
        .into_iter()
        .filter(|id| {
            id.strip_prefix("rogue_6_recruit_ticket_")
                .is_some_and(|id| {
                    matches!(
                        id,
                        "pioneer"
                            | "warrior"
                            | "tank"
                            | "sniper"
                            | "medic"
                            | "support"
                            | "caster"
                            | "special"
                    )
                })
        })
        .collect();
    if let Some(id) = tickets.get(rng_below(&mut rng, tickets.len())) {
        add(id, 1);
    }
}

/// 合并进两条开战路径共用的 unKeepBuff；只投影已有路径未处理的随队藏品。
pub(in crate::rlv2) fn command_recovery(
    pkg: &Package,
    current: &Value,
    property: &mut Value,
    earn: &mut Value,
) {
    for id in ["rogue_6_band_1", "rogue_6_band_2"] {
        for buff in held_buffs(pkg, current, id) {
            match (buff.key.as_str(), buff_text(&buff, "id")) {
                ("battle_extra_reward", Some("rogue_6_hp")) => {
                    let hp = &mut property["hp"];
                    let before = hp["current"].as_i64().unwrap_or(0);
                    let max = hp["max"].as_i64().unwrap_or(before);
                    let after = before
                        .saturating_add(buff.num("count").unwrap_or_default() as i64)
                        .min(max);
                    hp["current"] = json!(after);
                    earn["hp"] = json!(earn["hp"].as_i64().unwrap_or(0) + after - before);
                }
                ("battle_extra_drop", Some("rogue_6_shield")) => {
                    let before = property["shield"].as_i64().unwrap_or(0);
                    if before < buff.num("has_less").unwrap_or_default() as i64 {
                        let amount = buff.num("count").unwrap_or_default() as i64;
                        property["shield"] = json!(before.saturating_add(amount));
                        earn["shield"] = json!(earn["shield"].as_i64().unwrap_or(0) + amount);
                    }
                }
                _ => {}
            }
        }
    }
}

pub(in crate::rlv2) fn battle_runes(pkg: &Package, current: &Value) -> Vec<Value> {
    [
        (RIVER_RITE, "global_buff_normal"),
        (CHESSBOX, "level_char_limit_add"),
        (FAILURE_RELIC, "char_attribute_mul"),
    ]
    .into_iter()
    .flat_map(|(id, key)| {
        held_buffs(pkg, current, id)
            .into_iter()
            .filter(move |buff| buff.key == key)
    })
    .map(|buff| {
        let blackboard: Vec<_> = buff.entries.into_iter().map(|(key, value, text)| {
                json!({"key": key, "value": value.unwrap_or_default(), "valueStr": text})
            }).collect();
        json!({"key": buff.key, "blackboard": blackboard})
    })
    .collect()
}

#[derive(Default)]
struct ZoneEntryEffects {
    gold: i64,
    mercenary_count: usize,
}

fn zone_entry_effects(pkg: &Package, current: &Value, zone_id: &str) -> ZoneEntryEffects {
    let mut effects = ZoneEntryEffects::default();
    for (relic, item) in [(TREAD, "rogue_6_gold"), (CHESSBOX, "employ_6star")] {
        for buff in held_buffs(pkg, current, relic).iter().filter(|buff| {
            buff.key == "zone_into_reward"
                && buff_text(buff, "zone") == Some(zone_id)
                && buff_text(buff, "id") == Some(item)
        }) {
            let count = buff.num("count").unwrap_or_default() as i64;
            if relic == TREAD {
                effects.gold += count.max(0);
            } else {
                effects.mercenary_count += count.max(0) as usize;
            }
        }
    }
    effects
}

/// 从 RL06 应急助力白名单抽取未入队的六星。实例分配、mercenary::character 与通知由调用方复用。
fn zone_mercenary_ids(pkg: &Package, current: &Value, count: usize, seed: u64) -> Vec<String> {
    if count == 0 || !is_rl06(current) {
        return Vec::new();
    }
    let Some(items) = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .and_then(|detail| detail.list("Items"))
    else {
        return Vec::new();
    };
    let pool: BTreeSet<_> = (0..items.len())
        .filter_map(|i| items.table(i))
        .filter_map(|row| {
            let id = row.str("Key")?;
            (row.table("Value")?.i64("Type") == Some(50)
                && pkg
                    .record(CHARACTER_TABLE, CHARS_CONTAINER, id)?
                    .i64("Rarity")
                    == Some(5)
                && !super::super::mercenary::in_troop(current, id, false))
            .then(|| id.to_owned())
        })
        .collect();
    pick_n(seed, &pool.into_iter().collect::<Vec<_>>(), count)
}

/// 在 enter_floor 已投影地图后调用；传 cursor.zone，不是楼层号。首层先处理开局奖励与初始干员。
/// 返回局内队伍是否改变；佣兵直接写入候选队伍，和商店招募使用同样的实例结构。
pub(in crate::rlv2) fn on_enter_floor(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
    recalled: bool,
    now: i64,
) -> Result<bool, RuleError> {
    if !is_rl06(current)
        || !(1000..=1005).contains(&zone)
        || (!has_relic(current, CHESSBOX) && !has_relic(current, TREAD))
    {
        return Ok(false);
    }
    let key = zone.to_string();
    let projected = current["map"]["zones"][&key]["id"]
        .as_str()
        .ok_or_else(|| RuleError::internal("黑流树海分队进层时缺少区域 ID"))?;
    let zone_id = if recalled && projected == "zone_4" {
        "zone_4_1"
    } else {
        projected
    };
    let entry = entered_path(&key);
    if ext_get(state, &entry).as_ref().and_then(Value::as_str) == Some(zone_id) {
        return Ok(false);
    }
    let effects = zone_entry_effects(pkg, current, zone_id);
    let ids = zone_mercenary_ids(
        pkg,
        current,
        effects.mercenary_count,
        seed(now, THEME, &format!("band-employ|{key}|{zone_id}")),
    );
    let mut chars = None;
    if !ids.is_empty() {
        let mut next = current["troop"]["chars"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let first = super::super::recruit::next_troop_inst(state, &next)?;
        for (offset, id) in ids.iter().enumerate() {
            let inst = first
                .checked_add(offset as i64)
                .ok_or_else(|| RuleError::internal("对局干员实例编号已耗尽"))?;
            let character = super::super::mercenary::character(pkg, id, inst)
                .ok_or_else(|| RuleError::internal("黑流树海应急干员定义缺失"))?;
            next.insert(inst.to_string(), character);
        }
        chars = Some(next);
    }
    ext_set(state, &entry, json!(zone_id))?;
    if let Some(chars) = chars {
        current["troop"]["chars"] = Value::Object(chars);
    }
    if effects.gold > 0 {
        add_property_i64(player, "gold", effects.gold);
    }
    on_zone_revealed(state, pkg, current, player, zone, &current["map"])?;
    Ok(!ids.is_empty())
}

/// 加工品移动提交后、自然揭露之后执行；随机选择仍隐藏的节点，不将其标记为已访问。
pub(in crate::rlv2) fn vehicle_reveals(
    pkg: &Package,
    current: &Value,
    nodes: &Map<String, Value>,
    seed: u64,
) -> Vec<String> {
    let count = held_buffs(pkg, current, TREAD_BAND)
        .iter()
        .find(|buff| buff.key == "random_node_clear_on_vehicle_move")
        .and_then(|buff| buff.num("count"))
        .unwrap_or_default() as usize;
    if count == 0 {
        return Vec::new();
    }
    let mut hidden: Vec<_> = nodes
        .iter()
        .filter(|(_, node)| matches!(node["visibility"].as_i64(), Some(1 | 2)))
        .map(|(id, _)| id.clone())
        .collect();
    hidden.sort_unstable();
    pick_n(seed, &hidden, count)
}

/// 节点揭露落入候选 map 后调用，不要求当前操作使用了加工品。
/// map 可与 current.map 分离；同一个区域只发一次，追忆的 zone_4_1 独立。
pub(in crate::rlv2) fn on_zone_revealed(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    player: &mut Value,
    zone: i64,
    map: &Value,
) -> Result<i64, RuleError> {
    if !is_rl06(current) || !(1000..=1005).contains(&zone) || !has_relic(current, TREAD) {
        return Ok(0);
    }
    let key = zone.to_string();
    let area = &map["zones"][&key];
    let Some(nodes) = area["nodes"].as_object() else {
        return Ok(0);
    };
    if nodes.is_empty()
        || nodes
            .values()
            .any(|node| node["visibility"].as_i64() != Some(0))
    {
        return Ok(0);
    }
    let entered = ext_get(state, &entered_path(&key));
    let Some(zone_id) = entered
        .as_ref()
        .and_then(Value::as_str)
        .or_else(|| area["id"].as_str())
    else {
        return Ok(0);
    };
    let paid = reveal_paid_path(zone_id);
    if ext_get_i64(state, &paid).unwrap_or_default() != 0 {
        return Ok(0);
    }
    let gold = held_buffs(pkg, current, TREAD)
        .iter()
        .find(|buff| {
            buff.key == "zone_clear_reward"
                && buff_text(buff, "zone_id") == Some(zone_id)
                && buff_text(buff, "id") == Some("rogue_6_gold")
        })
        .and_then(|buff| buff.num("count"))
        .unwrap_or_default() as i64;
    if gold > 0 {
        ext_set_i64(state, &paid, 1)?;
        add_property_i64(player, "gold", gold);
    }
    Ok(gold)
}

/// 在节点探访时记真实节点类别（不是迷雾显示类型或流窜居民临时覆盖）。
/// PRTS 拟造物质编目 r450947 的已观测类别；同名的剧情节点只算一类。
fn geology_node_kind(pkg: &Package, node_type: i64) -> Option<i64> {
    match pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type) {
        Some("STORY_HIDDEN") => Some(32_768), // STORY
        Some(
            "BATTLE_NORMAL" | "BATTLE_ELITE" | "BATTLE_SAVAGE" | "BATTLE_BOSS" | "SCRAP_SHOP"
            | "BATTLE_SHOP" | "EMPLOY" | "DOOR" | "LIGHT" | "FINAL" | "EVACUATE" | "EMPTY"
            | "STORY" | "PORTAL" | "INCIDENT" | "SACRIFICE" | "REST" | "DUEL" | "WISH"
            | "EXPEDITION",
        ) => Some(node_type),
        _ => None,
    }
}

fn geology_node_types(state: &mut PlayerState) -> BTreeSet<i64> {
    match ext_get(state, GEOLOGY_NODE_TYPES) {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_i64).collect(),
        _ => BTreeSet::new(),
    }
}

/// 在移动计划的真实节点尚未改写前收集类型；仅在动作通过校验后提交。
pub(in crate::rlv2) fn record_geology_nodes(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    kinds: impl IntoIterator<Item = i64>,
) -> Result<(), RuleError> {
    if !is_rl06(current) || !has_relic(current, GEOLOGY_NOTES) {
        return Ok(());
    }
    let mut seen = geology_node_types(state);
    let before = seen.len();
    seen.extend(
        kinds
            .into_iter()
            .filter_map(|kind| geology_node_kind(pkg, kind)),
    );
    if before != seen.len() {
        ext_set(state, GEOLOGY_NODE_TYPES, json!(seen))?;
    }
    Ok(())
}

pub(in crate::rlv2) fn project_geology(state: &mut PlayerState, pkg: &Package, current: &mut Value) {
    if !has_relic(current, GEOLOGY_NOTES) {
        return;
    }
    let layers = geology_stacks(state, pkg, current);
    if let Some(relics) = current["inventory"]["relic"].as_object_mut() {
        for relic in relics
            .values_mut()
            .filter(|relic| relic["id"].as_str() == Some(GEOLOGY_NOTES))
        {
            relic["layer"] = json!(layers);
        }
    }
}

/// 供 UI 层数投影与战胜后的追加掉落共用，不改变藏品库存数量。
pub(in crate::rlv2) fn geology_stacks(state: &mut PlayerState, pkg: &Package, current: &Value) -> usize {
    held_buffs(pkg, current, GEOLOGY_NOTES)
        .iter()
        .find(|buff| buff.key == "layer_meet_node_types")
        .and_then(|buff| buff.num("max"))
        .map_or(0, |max| geology_node_types(state).len().min(max as usize))
}

/// 内容包只有 drop_extra_pool 的计数来源。暂沿用仓库调研 §4.2 的参考概率，
/// 改用实际种类数而非步数；池也复用现有藏品池，并过滤已持有与剧情藏品。
pub(in crate::rlv2) fn geology_battle_reward(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    now: i64,
    battle_id: &str,
    reward_index: usize,
) -> Option<Value> {
    let stacks = geology_stacks(state, pkg, current);
    if stacks == 0 {
        return None;
    }
    let mut rng = SeededRng::new(seed(now, THEME, &format!("band-geology|{battle_id}")));
    if !rng_chance(&mut rng, (0.20 + 0.02 * stacks as f64).min(0.60)) {
        return None;
    }
    let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)?;
    let id = super::super::blackstream_relics::draw(state, &detail, current, "drop_extra_pool",
        now, &format!("band-geology-drop|{battle_id}"), 1).pop()?;
    Some(json!({"index":reward_index, "done":0, "items":[{"id":id,"count":1,"sub":0}]}))
}
