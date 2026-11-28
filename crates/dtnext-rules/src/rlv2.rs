//! 集成战略 V2 规则门面。业务阶段按 run、exploration、battle、shop、recruit 等模块划分。
//! 跨阶段事件序号、确定性种子和运行计数器由 common 维护；状态仍由所属 shard 独占。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::rlv2_pools::{PoolKind, RunPoolConfig};
use crate::workshop_synth::{SeededRng, WorkshopRng};
use crate::RuleError;

pub(crate) mod blackstream;
use blackstream::{
    bands as blackstream_bands,
    battle as blackstream_battle,
    difficulty as blackstream_difficulty,
    effects as blackstream_effects,
    expedition as blackstream_expedition,
    mechanics as blackstream_mechanics,
    opening as blackstream_opening,
    progress as blackstream_progress,
    relic_archive as blackstream_relic_archive,
    relic_exchange as blackstream_relic_exchange,
    relics as blackstream_relics,
    scrap,
    story as blackstream_story,
};
pub(crate) mod caerula;
use caerula::{
    archive as caerula_archive,
    combat as caerula_combat,
    commission as caerula_commission,
    difficulty as caerula_difficulty,
    events as caerula_events,
    modes as caerula_modes,
    progress as caerula_progress,
    story as caerula_story,
};
pub(crate) mod jiyuan;
use jiyuan::{combat as jiyuan_combat, copper as jiyuan_copper, mechanics as jiyuan_mechanics, progress as jiyuan_progress};
pub(crate) mod phantom;
use phantom::{battle as phantom_battle, endings as phantom_endings, opening as phantom_opening};
pub(crate) mod sami;
use sami::{chaos as sami_chaos, exchange as sami_exchange, modes as sami_modes, progress as sami_progress, story as sami_story, totem as sami_totem};
pub(crate) mod sarkaz;
use sarkaz::{
    challenge as sarkaz_challenge,
    era as sarkaz_era,
    mechanics as sarkaz_mechanics,
    progress as sarkaz_progress,
    refresh as sarkaz_refresh,
    relics as sarkaz_relics,
    rescue as sarkaz_rescue,
    story as sarkaz_story,
    upgrade as sarkaz_upgrade,
    weights as sarkaz_weights,
    wish as sarkaz_wish,
};

mod battle;
mod battle_pass;
pub(crate) use battle_pass::sample_cap;
pub use battle_pass::{claim_samples, purchase_levels};
mod battle_reward;
pub(crate) mod collection;
pub use blackstream_expedition::{confirm_expedition_return, expedition_choice};
mod choice;
pub(crate) use choice::repair_empty_stashed_ticket_choices;
pub use caerula_commission::{node_mission, NodeMissionAction};
pub(crate) mod common;
pub(crate) mod development;
mod dice;
mod encounter;
mod exploration;
pub use jiyuan_copper::{copper_command, CopperCommand};
mod mercenary;
pub(crate) mod monthly;
pub use monthly::refresh_month_mission;
mod portal;
pub(crate) use portal::{repair_duel_node, reveal_walkable_from_cursor};
mod recruit;
pub(crate) use recruit::{repair_pending_reward_tickets, repair_recruit_skills};
mod recruit_effects;
mod run;
pub use sami_totem::{use_totem, UseTotemOutcome};
mod shop;
pub(crate) use shop::repair_rl06_shop_prices;
mod trader;
pub(crate) mod training;
mod training_effects;
pub use training::training_progress;

use battle::battle_id_for;
use battle_reward::grant_reward_item;
use common::{
    current_theme, default_ending, mode_id, next_event_index, pending_event, run_counter_add, seed,
    set_event_seq,
};
use dice::{
    challenge_group, free_reroll_available, group_for_choice, roll_dice_result, sancheck_group,
};

pub use battle::{
    battle_finish, battle_finish_with_data, move_and_battle_start, start_queued_battle,
    BattleFinishOutcome, BattleOutcome,
};
pub use battle_reward::{choose_battle_reward, finish_battle_reward};
use choice::{
    advance_after_node_leave, cursor_node, cursor_node_with_index, dice_event_content,
    merge_generated_zones,
};
pub use choice::{select_choice, SelectChoiceOutcome};
pub use development::unlock_buff;
pub use dice::dice_choice;
pub use exploration::{
    confirm_predict, confirm_zone_reward, finish_event, move_to, read_ending_change, reroll_node,
};
pub use portal::{
    grid_empty_step, grid_move_and_battle_start, grid_move_to, grid_read_step_zero,
    leave_special_zone,
};
pub use recruit::{
    active_recruit_ticket, choose_initial_recruit_set, close_recruit_ticket,
    get_ticket_assist_list, recruit_assist_char, recruit_char, stash_recruit_ticket,
    use_stashed_ticket, RecruitOutcome,
};
use recruit::{add_recruit_ticket_entry, gain_recruit_ticket};
pub use run::{
    choose_initial_explore_tool, choose_initial_relic, create_game, give_up_game, set_pinned,
};
pub use sarkaz::mechanics::{alchemy, alchemy_reward, lose_fragment, set_troop_carry, use_inspiration};
pub use sarkaz_upgrade::upgrade_node;
pub use scrap::{
    scrap_change_vehicle, scrap_discard, scrap_identify, scrap_sacrifice_choice,
    ScrapIdentifyOutcome,
};
pub use shop::shop_action_with_pushes;
use shop::{
    build_shop_content, find_shop_event, pending_has_battle, rebuild_shop_for_event,
    replace_shop_content, shop_content,
};
pub use shop::{buy_goods, leave_shop, refresh_shop, shop_action, shop_battle_start};
pub use trader::{bank_put, bank_withdraw, confirm_trader_return};

const RLV2_TABLE: &str = "roguelike_topic_table";
const RLV2_DETAILS: &str = "Details";
const RLV2_MODULES: &str = "Modules";

/// createGame 请求（契约 RoguelikeTopicCreateGameRequest）。
pub struct CreateGameArgs {
    pub theme: String,
    pub mode: String,
    pub mode_grade: i64,
    pub predefined_id: Option<String>,
    pub activity_id: Option<String>,
}

/// 放弃请求是否改变了对局。
pub enum GiveUpOutcome {
    Cleared,
    NoRun,
}

/// 内容包 Relics 条目里的一个 buff：Key 是效果名，Blackboard 是键值对表。
struct RelicBuff {
    key: String,
    entries: Vec<(String, Option<f64>, Option<String>)>,
}

impl RelicBuff {
    fn num(&self, key: &str) -> Option<f64> {
        self.entries
            .iter()
            .find(|(k, _, _)| k == key)
            .and_then(|(_, num, _)| *num)
    }

    fn text(&self, key: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|(k, _, _)| k == key)
            .and_then(|(_, _, text)| text.clone())
    }
}

/// 内容包里 band 升级组的一行（BandRef）。
#[derive(Clone)]
struct BandRefRow {
    band_level: i64,
    normal_band_id: String,
}

/// 内容包 RoguelikeEventType 的节点类型（与 rlv2_map.rs 的常量保持一致）。
const EV_SHOP: i64 = 8;
const EV_REST: i64 = 16;
const EV_WISH: i64 = 512;
const EV_SACRIFICE: i64 = 1_024;
const EV_EXPEDITION: i64 = 2_048;
const EV_BATTLE_SHOP: i64 = 4_096;
const EV_PORTAL: i64 = 8_192;
const EV_STORY: i64 = 32_768;
const EV_STORY_HIDDEN: i64 = 65_536;
const EV_EVACUATE: i64 = 16_777_216;

/// 内容包 Choices 的一行（选场景子集/预 roll 奖励用）。
#[derive(Clone)]
struct ChoiceRow {
    id: String,
    ty: i64,
    next_scene: String,
    func_icon: String,
    item_id: String,
    locked: String,
    description: String,
}

/// 读内容包 Choices 全表（保持内容包顺序）。
fn detail_choices(detail: &Record<'_>) -> Vec<ChoiceRow> {
    let mut out = Vec::new();
    let Some(list) = detail.list("Choices") else {
        return out;
    };
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else {
            continue;
        };
        let Some(id) = entry.str("Key") else {
            continue;
        };
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let display = value.table("DisplayData");
        let func_icon = display.as_ref()
            .and_then(|display| display.str("FuncIconId"))
            .unwrap_or_default()
            .to_string();
        out.push(ChoiceRow {
            id: id.to_string(),
            ty: value.i64("Type").unwrap_or(0),
            next_scene: value.str("NextSceneId").unwrap_or_default().to_string(),
            func_icon,
            item_id: display.as_ref().and_then(|row| row.str("ItemId")).unwrap_or_default().to_owned(),
            locked: value.str("LockedCoverDesc").unwrap_or_default().to_string(),
            description: value.str("Description").unwrap_or_default().to_string(),
        });
    }
    out
}

fn scene_choice_available(
    current: &Value,
    player: &Value,
    detail: &Record<'_>,
    choice: &ChoiceRow,
) -> bool {
    if current["game"]["theme"] == "rogue_6" && choice.ty == choice::CHOICE_USE_STASHED_TICKET {
        return recruit::stashed_ticket_count(current) > 0;
    }
    if let Some(enabled) = jiyuan_copper::relic_exchange::choice_available(detail, current, &choice.id) {
        return enabled;
    }
    if let Some(enabled) = jiyuan_copper::divine_choice_available(current, player, &choice.id, &choice.description) {
        return enabled;
    }
    if let Some(allowed) = sarkaz_story::choice_condition(current, &choice.id) {
        return allowed;
    }
    if let Some(available) = portal::sky_choice_condition(current, player, choice) {
        return available;
    }
    if let Some(available) = sami_story::choice_condition(current, &choice.id) {
        return available;
    }
    if sami_exchange::is_exchange(&choice.id) {
        return sami_exchange::allowed(current, detail, &choice.id);
    }
    if let Some(available) = sami_exchange::choice_condition(current, &choice.id) {
        return available;
    }
    if let Some(available) = jiyuan_mechanics::choice_condition(current, player, &choice.id) {
        return available;
    }
    if blackstream_story::handles(&choice.id)
        || matches!(
            choice.id.as_str(),
            "choice_ro6_scout_1"
                | "choice_ro6_scout_3"
                | "choice_ro6_final1_8"
                | "choice_ro6_final1_10"
        )
    {
        return blackstream_story::allowed(current, &choice.id);
    }
    match choice.id.as_str() {
        "choice_ro6_normal3_2" => return scrap::has_instance(current, "rogue_6_scrap_G_01"),
        "choice_ro6_normal5_1" => {
            return current["module"]["gridZone"]["stepRemain"]
                .as_i64()
                .unwrap_or(0)
                >= 3;
        }
        "choice_ro6_normal5_3" => {
            return blackstream_mechanics::has_relic(current, blackstream_relics::SOURCE_KEY);
        }
        _ => {}
    }
    let condition = if !choice.locked.is_empty() {
        choice.locked.as_str()
    } else {
        choice.description.as_str()
    };
    if condition.contains("抗干扰指数大于") {
        let required = condition
            .split_once("lose>")
            .and_then(|(_, rest)| rest.split_once("</>").map(|(value, _)| value))
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(i64::MAX);
        return current
            .pointer("/module/vision/value")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            > required;
    }
    if condition.contains("持有")
        && (condition.contains("get>笼控器</>") || condition.contains("lose>笼控器</>"))
    {
        return scrap::has_instance(current, "rogue_6_scrap_G_12");
    }
    if condition.contains("持有") || (condition.contains("至少") && !condition.contains("至少保留"))
    {
        let Some((_, rest)) = condition.split_once("get>") else {
            return false;
        };
        let Some((name, _)) = rest.split_once("</>") else {
            return false;
        };
        let Some(items) = detail.list("Items") else {
            return false;
        };
        let item_id = (0..items.len()).find_map(|index| {
            let item = items.table(index)?;
            let value = item.table("Value")?;
            (value.str("Name") == Some(name))
                .then(|| item.str("Key").map(str::to_string))
                .flatten()
        });
        let Some(item_id) = item_id else {
            return false;
        };
        let inventory = current.get("inventory");
        return inventory
            .and_then(|inventory| inventory.pointer(&format!("/consumable/{item_id}")))
            .and_then(Value::as_i64)
            .unwrap_or(0)
            > 0
            || inventory
                .and_then(|inventory| inventory.get("relic"))
                .and_then(Value::as_object)
                .is_some_and(|relics| {
                    relics
                        .values()
                        .any(|relic| relic.get("id").and_then(Value::as_str) == Some(&item_id))
                })
            || scrap::has_instance(current, &item_id);
    }
    if !choice.locked.is_empty() {
        return false;
    }
    if let Some(available) = caerula_story::choice_available(current, player, &choice.id) {
        return available;
    }
    if let Some(available) = caerula_events::choice_available(detail, current, &choice.id) {
        return available;
    }
    choice_costs_affordable(current, player, &choice.description)
}

fn choice_costs_affordable(current: &Value, player: &Value, description: &str) -> bool {
    let mut offset = 0;
    while let Some(relative) = description[offset..].find("lose>") {
        let start = offset + relative + "lose>".len();
        let Some(relative_end) = description[start..].find("</>") else {
            return false;
        };
        let end = start + relative_end;
        let token = description[start..end].trim();
        let context_end = description[end + 3..]
            .find("<@")
            .map(|relative| end + 3 + relative)
            .unwrap_or(description.len());
        let context = &description[end + 3..context_end];
        let amount = token.parse::<i64>().ok();
        if token.ends_with('%') || context.contains("概率") {
            offset = context_end;
            continue;
        }
        if description[..start].ends_with("零件箱容量<@ro6.lose>") {
            offset = context_end;
            continue;
        }
        let balance = if context.starts_with("票券") && current["game"]["theme"].as_str() == Some("rogue_5") {
            current["inventory"]["consumable"]["rogue_5_divinationkit"].as_i64().unwrap_or(0)
        } else if context.starts_with("烛火") && current["game"]["theme"].as_str() == Some("rogue_5") {
            player["cursor"]["zone"].as_i64()
                .and_then(|zone| current.pointer(&format!("/module/sky/zones/{zone}/ap")))
                .and_then(Value::as_i64).unwrap_or(0)
        } else if context.contains("源石锭") {
            player
                .pointer("/property/gold")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        } else if context.contains("目标生命上限") {
            player
                .pointer("/property/hp/max")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        } else if context.contains("目标生命") || context.contains("生命值") {
            player
                .pointer("/property/hp/current")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        } else if context.contains("希望") {
            let spent = player
                .pointer("/property/population/cost")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if current["game"]["theme"].as_str() == Some("rogue_1") {
                player.pointer("/property/population/max").and_then(Value::as_i64)
                    .unwrap_or(0).saturating_sub(spent)
            } else {
                spent
            }
        } else if context.contains("掷骰次数") {
            current
                .pointer("/module/dice/count")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        } else if context.contains("抗干扰指数") {
            current
                .pointer("/module/vision/value")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        } else if context.contains("灯火") {
            current
                .pointer("/module/san/sanity")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        } else if context.contains("护盾") {
            player
                .pointer("/property/shield")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        } else if context.contains("构想") || context.contains("思绪") {
            current
                .pointer("/module/fragment/fragments")
                .and_then(Value::as_object)
                .map(|fragments| {
                    fragments
                        .values()
                        .filter(|fragment| {
                            fragment.get("used").and_then(Value::as_bool) != Some(true)
                        })
                        .count() as i64
                })
                .unwrap_or(0)
        } else if context.contains("加工品") {
            scrap::count_by_prefix(current, "rogue_6_scrap_M_")
        } else if context.contains("自然物") {
            scrap::count_by_prefix(current, "rogue_6_scrap_G_")
        } else {
            return false;
        };
        let cost = match token {
            "全部" => balance,
            "一半" => (balance + 1) / 2,
            _ => amount
                .or_else(|| token.strip_suffix('件')?.parse().ok())
                .unwrap_or(i64::MAX),
        };
        if cost < 0 || balance < cost {
            return false;
        }
        if context.contains("至少保留") && balance - cost < 1 {
            return false;
        }
        if current["game"]["theme"].as_str() == Some("rogue_1")
            && context.contains("目标生命") && balance <= cost
        {
            return false;
        }
        if context.contains("目标生命上限") && balance <= cost {
            return false;
        }
        offset = context_end;
    }
    true
}

pub(super) fn scene_choice_available_id(
    current: &Value,
    player: &Value,
    detail: &Record<'_>,
    choice_id: &str,
) -> bool {
    detail_choices(detail)
        .iter()
        .find(|choice| choice.id == choice_id)
        .is_some_and(|choice| scene_choice_available(current, player, detail, choice))
}

/// 主题序号（"rogue_3" -> 3）。
fn theme_number(theme: &str) -> i64 {
    theme
        .strip_prefix("rogue_")
        .and_then(|rest| rest.parse::<i64>().ok())
        .unwrap_or(0)
}

/// 内容包 Items 里按类别筛 id 池（保持内容包顺序）。
fn item_pool(detail: &Record<'_>, theme: &str, kind: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(list) = detail.list("Items") else {
        return out;
    };
    let prefix = format!("{theme}_");
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else {
            continue;
        };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let ty = value.i64("Type").unwrap_or(0);
        let rarity = value.i64("Rarity").unwrap_or(0);
        let matched = match kind {
            "relic" => {
                ty == 9
                    && rarity >= 2
                    && key.starts_with(&prefix)
                    && !key.contains("_boss_")
                    && !(theme == "rogue_1" && phantom_endings::route_item(key))
                    && !(theme == "rogue_2" && caerula_story::quest_relic(key))
                    && !(theme == "rogue_3" && key.starts_with("rogue_3_relic_curse_"))
                    && !(matches!(theme, "rogue_5" | "rogue_6")
                        && key
                            .strip_prefix(&prefix)
                            .is_some_and(|id| id.starts_with("relic_final_")))
            }
            "totem" => {
                ty == 25 && key.starts_with(&prefix)
                    && !(theme == "rogue_3" && key.contains("_boss"))
            }
            "ticket" => ty == 7 && key.starts_with(&prefix),
            "tool" => ty == 13 && key.starts_with(&prefix),
            "vision" => ty == 28 && key.starts_with(&prefix),
            "fragment" => ty == 33 && key.starts_with(&prefix),
            "boss_relic" => ty == 9 && key.contains("_boss_"),
            _ => false,
        };
        if matched {
            out.push(key.to_string());
        }
    }
    out
}

fn item_pool_kind(kind: &str) -> PoolKind {
    match kind {
        "relic" => PoolKind::ItemRelic,
        "totem" => PoolKind::ItemTotem,
        "ticket" => PoolKind::ItemTicket,
        "tool" => PoolKind::ItemTool,
        "vision" => PoolKind::ItemVision,
        "fragment" => PoolKind::ItemFragment,
        "boss_relic" => PoolKind::ItemBossRelic,
        _ => PoolKind::ItemRelic,
    }
}

/// 可进入的场景池：先按主题前缀过滤，再按节点类型挑事件族；未知类型用通用事件池。
fn scene_pool(detail: &Record<'_>, theme: &str, node_type: i64) -> Vec<String> {
    if theme == "rogue_2" && node_type == EV_PORTAL {
        return vec!["scene_ro2_teleport_enter".into()];
    }
    let mut all = Vec::new();
    let mut themed = Vec::new();
    let short = format!("scene_ro{}_", theme_number(theme));
    let Some(list) = detail.list("ChoiceScenes") else {
        return all;
    };
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else {
            continue;
        };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        if !key.ends_with("_enter") {
            continue;
        }
        if theme == "rogue_6"
            && node_type != EV_EVACUATE
            && key.starts_with("scene_ro6_evacuate")
        {
            continue;
        }
        if theme == sarkaz_mechanics::THEME && key == "scene_ro4_normal8_enter" {
            continue;
        }
        if theme == "rogue_1" {
            let matches_node = match node_type {
                EV_REST => key == "scene_rest_enter",
                64 => key.starts_with("scene_treasure"),
                128 => key.starts_with("scene_ent"),
                _ => !key.starts_with("scene_treasure") && !key.starts_with("scene_ent")
                    && key != "scene_rest_enter" && key != "scene_startbuff_enter"
                    && !phantom_endings::route_scene(key),
            };
            if matches_node {
                all.push(key.to_owned());
            }
            continue;
        }
        if theme == "rogue_2" && caerula_story::story_scene(key) {
            continue;
        }
        all.push(key.to_string());
        if key.starts_with(&short) {
            themed.push(key.to_string());
        }
    }
    if theme == "rogue_1" {
        return all;
    }
    let base = if themed.is_empty() {
        all.clone()
    } else {
        themed
    };
    let keyword = match node_type {
        EV_REST => Some("rest"),
        EV_WISH => Some("wish"),
        EV_SACRIFICE => Some("sacrifice"),
        EV_PORTAL => Some("portal"),
        262_144 if theme == "rogue_6" => Some("sala"),
        8_388_608 if theme == "rogue_6" => Some("final"),
        EV_EVACUATE if theme == "rogue_6" => Some("evacuate"),
        EV_EXPEDITION => Some("expedition"),
        EV_STORY | EV_STORY_HIDDEN => Some("story"),
        _ => None,
    };
    if let Some(keyword) = keyword {
        let needle = format!("_{keyword}");
        let hit: Vec<String> = base
            .iter()
            .filter(|scene| scene.contains(&needle))
            .cloned()
            .collect();
        if !hit.is_empty() {
            return hit;
        }
        // rogue_3/4/5 的 wish 对应 chest 家族；3/4/5/6 的 expedition 对应 scout。
        let alt = match keyword {
            "wish" => Some("_chest"),
            "expedition" => Some("_scout"),
            _ => None,
        };
        if let Some(alt) = alt {
            let hit: Vec<String> = base
                .iter()
                .filter(|scene| scene.contains(alt))
                .cloned()
                .collect();
            if !hit.is_empty() {
                return hit;
            }
        }
    }
    let special = [
        "_story",
        "_portal",
        "_sacrifice",
        "_sala",
        "_rest",
        "_chest",
        "_wish",
        "_task",
        "_scout",
        "_expedition",
        "_month",
        "_startbuff",
        "_fin",
    ];
    let generic: Vec<String> = base
        .iter()
        .filter(|scene| {
            (!special.iter().any(|needle| scene.contains(needle))
                || (theme == "rogue_6"
                    && node_type == 32
                    && matches!(
                        scene.as_str(),
                        "scene_ro6_task1_enter" | "scene_ro6_task2_enter"
                    )))
                && !(theme == "rogue_6"
                    && [
                        "_bomb1_",
                        "_chimera2_",
                        "_revive_",
                        "_end1_",
                        "_end2_",
                        "_end3_",
                        "_end4_",
                        "_end5_",
                        "_surprise_",
                    ]
                    .iter()
                    .any(|key| scene.contains(key)))
                && !(theme == "rogue_5"
                    && [
                        "_heaven3_",
                        "_bosslokk_",
                        "_camp1_",
                        "_camp2_",
                        "_end1_",
                        "_end2_",
                        "_end3_",
                    ]
                    .iter()
                    .any(|key| scene.contains(key)))
        })
        .cloned()
        .collect();
    if !generic.is_empty() {
        return generic;
    }
    if base.is_empty() {
        all
    } else {
        base
    }
}

/// SCENE 事件内容：按节点类型挑场景族 → 随机场景 → choices 子集 → 预 roll 奖励。
///
/// WEAK（docs/research/rlv2-move-scene.md R1/R2）：内容包没有 scene→choice 映射、
/// 子集权重与节点→场景映射，这里按抓包规律拟合（1~4 项、剔除 LEAVE、locked 项可现 0、
/// 随机奖励类预 roll）。确定性由 (now, theme, event_index) 派生，WAL 重放一致。
fn build_scene_content(
    state: &mut PlayerState,
    detail: &Record<'_>,
    theme: &str,
    node_type: i64,
    current: &Value,
    player: &Value,
    now: i64,
    event_index: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Result<Value, RuleError> {
    if theme == "rogue_2" && node_type == caerula_commission::NODE {
        return Ok(caerula_commission::offer(detail, player, now, event_index));
    }
    let mut scenes = scene_pool(detail, theme, node_type);

    if theme == "rogue_6" && node_type == 32 {
        let zone = player
            .pointer("/cursor/zone")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        scenes.retain(|id| match id.as_str() {
            "scene_ro6_normal2_enter" => (1002..=1004).contains(&zone),
            "scene_ro6_normal5_enter" => zone == 1003,
            "scene_ro6_task1_enter" => (1003..=1004).contains(&zone),
            "scene_ro6_task2_enter" => (1001..=1003).contains(&zone),
            _ => true,
        });
    }
    if theme == "rogue_6" && node_type == EV_PORTAL {
        let zone = player
            .pointer("/cursor/zone")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        scenes.retain(|id| {
            id.strip_prefix("scene_ro6_portal")
                .and_then(|tail| tail.as_bytes().first().copied())
                .filter(u8::is_ascii_digit)
                .is_some_and(|n| portal::portal_family_available(usize::from(n - b'0'), zone))
        });
    }
    if scenes.is_empty() {
        return Err(RuleError::bad_request("该主题没有可用的场景事件"));
    }
    let mut rng = SeededRng::new(seed(
        now,
        theme,
        &format!("scene|{node_type}|{event_index}"),
    ));
    let index = pool_index(&mut rng, &scenes, pool_config, PoolKind::Scene)
        .ok_or_else(|| RuleError::bad_request("场景池没有启用的候选"))?;
    let scene_id = scenes[index].clone();
    let stem = scene_id
        .strip_prefix("scene_")
        .unwrap_or(&scene_id)
        .strip_suffix("_enter")
        .unwrap_or("")
        .to_string();
    let family_prefix = format!("choice_{stem}_");
    let all_choices = detail_choices(detail);
    let family: Vec<ChoiceRow> = all_choices
        .iter()
        .filter(|choice| choice.id.starts_with(&family_prefix) && choice.ty != 1)
        .filter(|choice| {
            pool_config.and_then(|config| config.weight(PoolKind::SceneChoice, &choice.id))
                != Some(0)
        })
        .cloned()
        .collect();
    let exact = encounter::scene_choices(detail, &scene_id);
    let selected: Vec<ChoiceRow> = if exact.is_empty() {
        let count = if family.is_empty() {
            0
        } else {
            1 + rng_below(&mut rng, family.len().min(4))
        };
        let choice_ids: Vec<String> = family.iter().map(|choice| choice.id.clone()).collect();
        pool_pick_indices(
            &mut rng,
            &choice_ids,
            count,
            pool_config,
            PoolKind::SceneChoice,
        )
        .into_iter()
        .filter_map(|index| family.get(index).cloned())
        .collect()
    } else {
        exact
            .iter()
            .filter_map(|id| all_choices.iter().find(|choice| choice.id == *id).cloned())
            .collect()
    };
    let mut choices = Map::new();
    let mut additional = Map::new();
    let unlocked = (theme == "rogue_6")
        .then(|| development::run_unlocked(state))
        .flatten();
    let scrap_exchange_unlocked = if theme == "rogue_6" && node_type == EV_SACRIFICE {
        buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_8")
            && current
                .pointer("/module/scrap/inventory")
                .and_then(Value::as_object)
                .is_some_and(|items| !items.is_empty())
    } else {
        false
    };
    for choice in &selected {
        if theme == "rogue_5"
            && (!training_effects::choice_available(state, &choice.id)
                || !jiyuan_mechanics::show_choice(state, current, &choice.id))
        {
            continue;
        }
        if choice.id == "choice_ro6_rest_7"
            && !buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_59")
        {
            continue;
        }
        if choice.func_icon == "sacrifice_scrap" && !scrap_exchange_unlocked {
            continue;
        }
        let value = i64::from(scene_choice_available(current, player, detail, choice));
        choices.insert(choice.id.clone(), json!(value));
        let rewards = if value == 0 {
            Vec::new()
        } else {
            roll_choice_rewards(
                state,
                detail,
                theme,
                current,
                &stem,
                choice,
                now,
                event_index,
                pool_config,
            )
        };
        additional.insert(choice.id.clone(), json!({ "rewards": rewards }));
    }
    if theme == "rogue_6"
        && node_type == EV_REST
        && buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_59")
    {
        let has_ticket = recruit::stashed_ticket_count(current) > 0;
        choices.insert("choice_ro6_rest_7".into(), json!(i64::from(has_ticket)));
        additional.insert("choice_ro6_rest_7".into(), json!({"rewards":[]}));
    }
    Ok(json!({
        "id": scene_id,
        "choices": choices,
        "choiceAdditional": additional,
        "independent": false,
    }))
}

/// choice 的预 roll 奖励：随机奖励类（藏品/图腾）在生成 SCENE 时定格。
///
/// WEAK：内容包没有奖励池映射，按 DisplayData.FuncIconId 归类；ro2 task 场景的
/// MISSION 奖励池（rogue_2_task_*）不在内容包 Items 里，暂不预 roll。
fn roll_choice_rewards(
    state: &mut PlayerState,
    detail: &Record<'_>,
    theme: &str,
    current: &Value,
    stem: &str,
    choice: &ChoiceRow,
    now: i64,
    event_index: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Vec<Value> {
    if stem.contains("task") || (theme == "rogue_2" && !choice.item_id.is_empty()) {
        return Vec::new();
    }
    if let Some(id) = caerula_events::encounter_relic(&choice.id, now, &event_index.to_string()) {
        return vec![json!({"id":id,"type":"ITEM","count":1})];
    }
    let kind = match choice.func_icon.as_str() {
        "relic" => "relic",
        "totem" => "totem",
        "unknown" if choice.description.contains("密文板") => "totem",
        "unknown"
            if choice.description.contains("随机收藏品")
                || choice.description.contains("随机神秘收藏品") =>
        {
            "relic"
        }
        _ => return Vec::new(),
    };
    let mut pool_kind = item_pool_kind(kind);
    let mut pool = if theme == "rogue_6" && kind == "relic" {
        let source = blackstream_relics::encounter_pool(stem, &choice.id);
        let mut pool = blackstream_relics::pool(state, detail, current, source);
        if pool.is_empty() {
            pool.extend(blackstream_relics::fallback(current));
        }
        pool
    } else if theme == "rogue_2" {
        caerula_archive::pool(state, detail, current, kind)
    } else {
        item_pool(detail, theme, kind)
    };
    if pool.is_empty() && kind == "totem" {
        pool = item_pool(detail, theme, "relic");
        pool_kind = PoolKind::ItemRelic;
    }
    if pool.is_empty() {
        return Vec::new();
    }
    let mut rng = SeededRng::new(seed(
        now,
        theme,
        &format!("reward|{event_index}|{}", choice.id),
    ));
    let count = if theme == "rogue_6" && kind == "relic" {
        choice::description_get_count(&choice.description).clamp(1, 10) as usize
    } else {
        1
    };
    pool_pick_indices(&mut rng, &pool, count, pool_config, pool_kind)
        .into_iter()
        .map(|index| {
            json!({
        "id":pool[index],"type":"ITEM","count":1
            })
        })
        .collect()
}

/// SeededRng 的 [0, n) 取样。
fn rng_below(rng: &mut SeededRng, n: usize) -> usize {
    if n <= 1 {
        0
    } else {
        (rng.next_f64() * n as f64) as usize
    }
}

fn active_pool_config(
    state: &mut PlayerState,
    theme: &str,
) -> Result<Option<RunPoolConfig>, RuleError> {
    crate::ext::ext_get(state, &["rlv2", "run", "poolConfigV1"])
        .as_ref()
        .map(|snapshot| RunPoolConfig::from_snapshot(theme, snapshot))
        .transpose()
}

fn pool_index(
    rng: &mut SeededRng,
    ids: &[String],
    config: Option<&RunPoolConfig>,
    kind: PoolKind,
) -> Option<usize> {
    if ids.is_empty() {
        return None;
    }
    let weighted =
        config.is_some_and(|config| ids.iter().any(|id| config.weight(kind, id).is_some()));
    if !weighted {
        return Some(rng_below(rng, ids.len()));
    }
    let total: usize = ids
        .iter()
        .map(|id| usize::from(config.and_then(|value| value.weight(kind, id)).unwrap_or(1)))
        .sum();
    if total == 0 {
        return None;
    }
    let mut selected = rng_below(rng, total);
    for (index, id) in ids.iter().enumerate() {
        let weight = usize::from(config.and_then(|value| value.weight(kind, id)).unwrap_or(1));
        if selected < weight {
            return Some(index);
        }
        selected -= weight;
    }
    None
}

fn pool_pick_indices(
    rng: &mut SeededRng,
    ids: &[String],
    count: usize,
    config: Option<&RunPoolConfig>,
    kind: PoolKind,
) -> Vec<usize> {
    if ids.is_empty() || count == 0 {
        return Vec::new();
    }
    let weighted =
        config.is_some_and(|config| ids.iter().any(|id| config.weight(kind, id).is_some()));
    if !weighted {
        let mut indices: Vec<usize> = (0..ids.len()).collect();
        for i in (1..indices.len()).rev() {
            let j = rng_below(rng, i + 1);
            indices.swap(i, j);
        }
        indices.truncate(count.min(indices.len()));
        indices.sort_unstable();
        return indices;
    }
    let mut remaining: Vec<usize> = (0..ids.len()).collect();
    let mut picked = Vec::new();
    for _ in 0..count.min(ids.len()) {
        let candidates: Vec<String> = remaining.iter().map(|&index| ids[index].clone()).collect();
        let Some(position) = pool_index(rng, &candidates, config, kind) else {
            break;
        };
        picked.push(remaining.remove(position));
    }
    picked.sort_unstable();
    picked
}

fn pick_pool_n(
    rng_seed: u64,
    ids: &[String],
    count: usize,
    config: Option<&RunPoolConfig>,
    kind: PoolKind,
) -> Vec<String> {
    let mut rng = SeededRng::new(rng_seed);
    pool_pick_indices(&mut rng, ids, count, config, kind)
        .into_iter()
        .filter_map(|index| ids.get(index).cloned())
        .collect()
}

/// SeededRng 的概率判定，供跨模块规则共用。
pub(super) fn rng_chance(rng: &mut SeededRng, probability: f64) -> bool {
    rng.next_f64() < probability
}

// 内容包读取
// ---------------------------------------------------------------------------

/// 把请求里的 mode 归一为内容包的 ModeId 枚举名。接受枚举名，也接受数字字符串。
fn normalize_mode_name(mode: &str) -> Option<&'static str> {
    match mode.trim().to_ascii_uppercase().as_str() {
        "EASY" | "1" => Some("EASY"),
        "NORMAL" | "2" => Some("NORMAL"),
        "MONTH_TEAM" | "5" => Some("MONTH_TEAM"),
        "CHALLENGE" | "6" => Some("CHALLENGE"),
        _ => None,
    }
}

/// 按 (ModeId, ModeGrade, PredefinedId) 三元组选 Init 行。
///
/// - NORMAL/EASY：ModeGrade 精确匹配，null 是独立的一行（按 0 比较，与参考实现一致）；
/// - MONTH_TEAM/CHALLENGE：ModeGrade 为 null，按 PredefinedId 匹配（month_team_N /
///   rogue_N_challenge_NN）。
fn find_init_row<'a>(
    detail: &Record<'a>,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
) -> Option<Record<'a>> {
    let init = detail.list("Init")?;
    let want_id = mode_id(mode);
    let predefined = predefined.unwrap_or("");
    for i in 0..init.len() {
        let Some(row) = init.table(i) else { continue };
        if row.i64("ModeId") != Some(want_id) {
            continue;
        }
        let row_grade = row.i64("ModeGrade").unwrap_or(0);
        let row_predefined = row.str("PredefinedId").unwrap_or("");
        let matched = if want_id == 2 || want_id == 1 {
            row_grade == mode_grade
        } else {
            row_predefined == predefined
        };
        if matched {
            return Some(row);
        }
    }
    None
}

/// 读 record 里的 vec:string 字段（缺失返回空）。
fn vec_strings(record: &Record<'_>, field: &str) -> Vec<String> {
    let Some(list) = record.list(field) else {
        return Vec::new();
    };
    (0..list.len())
        .filter_map(|i| list.str(i).map(str::to_string))
        .collect()
}

/// 开局 property。hp.current/max 取 InitialHp/InitialMaxHp（MaxHp 为 null 时回退 Hp，
/// rogue_1 全表如此）；level/exp 不重置（官方 create 沿用上一局）。
fn init_property(init: &Record<'_>, previous: Option<&Value>) -> Value {
    let hp = init.i64("InitialHp").unwrap_or(0);
    let max_hp = init.i64("InitialMaxHp").unwrap_or(hp);
    let gold = init.i64("InitialGold").unwrap_or(0);
    // InitialPopulation 在 MONTH_TEAM/CHALLENGE 行可为 null；回退到普通难度默认 6（推断）。
    let population = init.i64("InitialPopulation").unwrap_or(6);
    let capacity = init.i64("InitialSquadCapacity").unwrap_or(6);
    let shield = init.i64("InitialShield").unwrap_or(0);
    let level = previous
        .and_then(|p| p.get("level"))
        .and_then(Value::as_i64)
        .unwrap_or(1);
    let exp = previous
        .and_then(|p| p.get("exp"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    json!({
        "exp": exp,
        "level": level,
        "maxLevel": 10,
        "hp": { "current": hp, "max": max_hp },
        "gold": gold,
        "shield": shield,
        "capacity": capacity,
        "population": { "cost": 0, "max": population },
        "conPerfectBattle": 0,
    })
}

/// 等价难度：Difficulties 里 ModeDifficulty 与 Grade 都对得上的行的 EquivalentGrade，
/// 缺失时退回请求难度（普通难度 grade 15 的官服抓包 equivalentGrade=15）。
fn equivalent_grade(detail: &Record<'_>, mode: &str, mode_grade: i64) -> i64 {
    let Some(rows) = detail.list("Difficulties") else {
        return mode_grade;
    };
    let want = mode_id(mode);
    for i in 0..rows.len() {
        let Some(row) = rows.table(i) else { continue };
        if row.i64("ModeDifficulty") != Some(want) {
            continue;
        }
        if row.i64("Grade").unwrap_or(0) != mode_grade {
            continue;
        }
        return row.i64("EquivalentGrade").unwrap_or(mode_grade);
    }
    mode_grade
}

/// 是否到达过第 3 层（决定 outer.support：官方 createGame 的归航信标支持开关）。
///
/// 参考实现按 stageCnt 键匹配 ro<N>_[ne]_[23]_ / ro<N>_(b|c)_[23]；这里手写同样的判断，
/// 不引入正则依赖。
fn has_reached_zone3(record: &Value) -> bool {
    let Some(stage_cnt) = record.get("stageCnt").and_then(Value::as_object) else {
        return false;
    };
    stage_cnt.keys().any(|key| {
        let Some((head, tail)) = key.split_once('_') else {
            return false;
        };
        if !head.starts_with("ro") || !head[2..].chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        let mut parts = tail.split('_');
        let Some(kind) = parts.next() else {
            return false;
        };
        let Some(num) = parts.next().and_then(|n| n.parse::<i64>().ok()) else {
            return false;
        };
        match kind {
            // ro<N>_n_2_5 / ro<N>_e_3_1：层号之后还有节点号。
            "n" | "e" => num >= 2 && parts.next().is_some(),
            // ro<N>_b_3 / ro<N>_c_2：节点号就是层号。
            "b" | "c" => num >= 2,
            _ => false,
        }
    })
}

/// 建立/补齐 outer.<theme> 的节。只补缺失键，已有值一律不动（真实档历史不能覆盖）。
///
/// 形状以 2.7.71 真实存档为准：collect 12 个字典、bank/bp/buff/mission 的 NONE 初值、
/// record 的 last/stageCnt/bandCnt（rogue_3..6 另有 bandGrade）。monthTeam/challenge/
/// activity 不预建（存档里 rogue_5/rogue_6 也没有 monthTeam）。
fn ensure_outer_theme(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    init: &Record<'_>,
) -> Result<(), RuleError> {
    let existing = state.get(&["rlv2", "outer", theme]);
    let mut outer = existing
        .as_ref()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let mut collect = outer
        .get("collect")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for key in [
        "relic",
        "capsule",
        "activeTool",
        "bgm",
        "pic",
        "chat",
        "band",
        "buff",
        "endBook",
        "mode",
        "recruitSet",
        "chatV2",
    ] {
        if !collect.contains_key(key) {
            collect.insert(key.to_string(), json!({}));
        }
    }
    // collect.band：keys = InitialBandRelic ∪ BandRef.ItemId；基础分队 state=1，进阶分队 0。
    // 已有 band 条目绝不重写（真实档 22 条全是已解锁 state=1）。
    let mut band = collect
        .get("band")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let band_refs = band_ref_rows(detail);
    let mut band_ids: Vec<String> = vec_strings(init, "InitialBandRelic");
    for (id, _) in &band_refs {
        if !band_ids.contains(id) {
            band_ids.push(id.clone());
        }
    }
    for id in band_ids {
        if theme == "rogue_6" {
            if let Some(gate) = development::band_gate(&id) {
                let open = buff_unlocked(
                    outer.get("buff").and_then(|buff| buff.get("unlocked")),
                    gate,
                );
                band.insert(id, json!({"state": i64::from(open), "progress":null}));
                continue;
            }
        }
        if band.contains_key(&id) {
            continue;
        }
        let level = band_refs
            .iter()
            .find(|(key, _)| key == &id)
            .map(|(_, row)| row.band_level)
            .unwrap_or(0);
        let unlocked = match theme {
            "rogue_1" => level == 0 && id == "rogue_1_band_1",
            "rogue_2" => level == 0 && !caerula_progress::conditionally_unlocked_band(&id),
            "rogue_3" => id == "rogue_3_band_1",
            "rogue_6" => level == 0 && !blackstream_progress::conditional_band(&id),
            _ => level == 0,
        };
        band.insert(id, json!({"state": i64::from(unlocked), "progress": null}));
    }
    collect.insert("band".into(), Value::Object(band));
    outer.insert("collect".into(), Value::Object(collect));

    outer
        .entry("bank".to_string())
        .or_insert_with(|| json!({ "show": false, "current": 0, "record": 0, "reward": {} }));
    outer
        .entry("bp".to_string())
        .or_insert_with(|| json!({ "point": 0, "reward": {} }));
    outer
        .entry("buff".to_string())
        .or_insert_with(|| json!({ "pointOwned": 0, "pointCost": 0, "unlocked": {}, "score": 0 }));
    outer
        .entry("mission".to_string())
        .or_insert_with(|| json!({ "updateId": "", "refresh": 0, "list": [] }));
    if !outer.contains_key("record") {
        let mut record = Map::new();
        record.insert("last".into(), json!(0));
        record.insert("stageCnt".into(), json!({}));
        record.insert("bandCnt".into(), json!({}));
        record.insert("bandGrade".into(), json!({}));
        outer.insert("record".into(), Value::Object(record));
    }

    let _ = pkg; // 目前的初值都来自 Init/BandRef，保留参数方便后续切片接 ModuleConsts。
    state.set_value(&["rlv2", "outer", theme], Value::Object(outer))?;
    Ok(())
}

/// BandRef（band 升级组）：ItemId → (BandLevel, NormalBandId)。没有 Bands 表，这是唯一来源。
fn band_ref_rows(detail: &Record<'_>) -> Vec<(String, BandRefRow)> {
    let Some(rows) = detail.list("BandRef") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..rows.len() {
        let Some(entry) = rows.table(i) else { continue };
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let Some(item_id) = value.str("ItemId").map(str::to_string) else {
            continue;
        };
        out.push((
            item_id,
            BandRefRow {
                band_level: value.i64("BandLevel").unwrap_or(0),
                normal_band_id: value.str("NormalBandId").unwrap_or("").to_string(),
            },
        ));
    }
    out
}

/// GAME_INIT_RELIC 的候选 items（键 "0".."n"，值 {id,count:1}）。
///
/// 官方行为（抓包 + 参考实现）：collect.band 未初始化时全给；已初始化时只给已解锁
/// （state==1）的，而且进阶分队只保留每组最高阶（抓包里 22 个候选只剩 13 个：
/// 基础 10 + band_14/18/22）。这里两个条件都实现，fresh 账号因此只看到基础 10 个。
fn init_relic_items(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    init: &Record<'_>,
    mode: &str,
) -> Value {
    let ids = vec_strings(init, "InitialBandRelic");
    let band = state
        .get(&["rlv2", "outer", theme, "collect", "band"])
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let band_refs = band_ref_rows(detail);
    let special = theme == "rogue_2" && matches!(mode, "MONTH_TEAM" | "CHALLENGE");
    let available = |id: &str| {
        if special && !band_refs.iter().any(|(key, row)| key == id && row.band_level > 0) {
            return true;
        }
        band.is_empty() || band.get(id).and_then(|row| row["state"].as_i64()) == Some(1)
    };
    let max_level: std::collections::HashMap<String, i64> = {
        let mut map: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
        for (id, row) in &band_refs {
            if row.normal_band_id.is_empty()
                || theme == "rogue_2" && (!available(id) || !ids.contains(id))
            {
                continue;
            }
            let level = row.band_level;
            let _ = id;
            map.entry(row.normal_band_id.clone())
                .and_modify(|cur| *cur = (*cur).max(level))
                .or_insert(level);
        }
        map
    };
    let mut items = Map::new();
    let mut slot = 0i64;
    for id in ids {
        if theme == "rogue_5" && matches!(id.as_str(), "rogue_5_band_3" | "rogue_5_band_4") {
            if id == "rogue_5_band_3" {
                let granted = training_effects::account_band(state, pkg, theme, &id).unwrap_or(&id);
                items.insert(slot.to_string(), json!({"id":granted,"count":1}));
                slot += 1;
            }
            continue;
        }
        if !band.is_empty() {
            if !available(&id) {
                continue;
            }
            // 进阶分队只出该组的最高阶（抓包里 22 个候选只剩 13 个：band_14/18/22 +
            // 不属于任何升级组的基础 band_1..10；band_11/15/19 这种组内 0 阶也被挡掉）。
            if let Some((_, row)) = band_refs.iter().find(|(key, _)| key == &id) {
                let top = max_level
                    .get(&row.normal_band_id)
                    .copied()
                    .unwrap_or(row.band_level);
                if row.band_level != top {
                    continue;
                }
            }
        }
        items.insert(slot.to_string(), json!({ "id": id, "count": 1 }));
        slot += 1;
    }
    Value::Object(items)
}

/// GAME_INIT_GIFT：outer.record.legacy 里每个 legacy 藏品的 init_gift 效果合并成 items
/// （按物品 id 聚合，保持首次出现顺序）。只有 veteran 账号（到达过第 3 层）才可能有 legacy。
fn init_gift_items(pkg: &Package, theme: &str, legacy: &[String]) -> Vec<Value> {
    let mut order: Vec<String> = Vec::new();
    let mut counts: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for id in legacy {
        let Some(buffs) = relic_buffs(pkg, theme, id) else {
            continue;
        };
        for buff in buffs {
            if buff.key != "init_gift" {
                continue;
            }
            let (Some(item), Some(count)) = (buff.text("id"), buff.num("count")) else {
                continue;
            };
            let count = count as i64;
            if count <= 0 {
                continue;
            }
            if !counts.contains_key(&item) {
                order.push(item.clone());
            }
            *counts.entry(item).or_insert(0) += count;
        }
    }
    order
        .into_iter()
        .map(|id| {
            let count = counts.get(&id).copied().unwrap_or(1);
            json!({ "id": id, "count": count })
        })
        .collect()
}

/// 深入调查（CHALLENGE）开局的探索工具选项字典。
///
/// 内容包 `ExploreTools` 的 key 顺序就是客户端展示与 `select` 使用的键序；
/// 只有 CHALLENGE 且该主题确实登记了工具时才返回 Some。
fn challenge_explore_tool_items(detail: &Record<'_>, mode: &str) -> Option<Value> {
    if mode != "CHALLENGE" {
        return None;
    }
    let rows = detail.list("ExploreTools")?;
    let mut items = Map::new();
    let mut slot = 0usize;
    for index in 0..rows.len() {
        let Some(entry) = rows.table(index) else {
            continue;
        };
        let Some(id) = entry.str("Key") else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        items.insert(slot.to_string(), json!({ "id": id, "count": 1 }));
        slot += 1;
    }
    (!items.is_empty()).then_some(Value::Object(items))
}

/// 在 Details.<theme>.Relics 里按 id 找藏品记录。
fn find_relic<'a>(pkg: &'a Package, theme: &str, relic_id: &str) -> Option<Record<'a>> {
    let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme)?;
    let relics = detail.list("Relics")?;
    for i in 0..relics.len() {
        let entry = relics.table(i)?;
        if entry.str("Key") == Some(relic_id) {
            return entry.table("Value");
        }
    }
    None
}

/// 藏品效果表：Buffs 每行 Key 是效果名，Blackboard 是 list<Blackboard_DataPair>。
fn relic_buffs(pkg: &Package, theme: &str, relic_id: &str) -> Option<Vec<RelicBuff>> {
    let relic = find_relic(pkg, theme, relic_id)?;
    let buffs = relic.list("Buffs")?;
    let mut out = Vec::new();
    for i in 0..buffs.len() {
        let Some(buff) = buffs.table(i) else { continue };
        let Some(key) = buff.str("Key").map(str::to_string) else {
            continue;
        };
        let mut entries = Vec::new();
        if let Some(pairs) = buff.list("Blackboard") {
            for j in 0..pairs.len() {
                let Some(pair) = pairs.table(j) else { continue };
                let Some(pkey) = pair.str("Key").map(str::to_string) else {
                    continue;
                };
                // Value 是 float 字段：数值型 blackboard 用它；文本型用 ValueStr。
                let num = pair.f32("Value").map(f64::from);
                let text = pair.str("ValueStr").map(str::to_string);
                entries.push((pkey, num, text));
            }
        }
        out.push(RelicBuff { key, entries });
    }
    Some(out)
}

/// 逐行全表扫描的开销说明：Relics 每个主题最多 576 行，开局只调 1~2 次，不做索引。

/// band 变体：内容包里存在 "<id>_<数字>" 形式的藏品时，按确定性种子选一个
/// （参考实现 pickBandGrant 对 rogue_5_band_23 这么做；其它 band 没有变体就原样返回）。
fn pick_band_grant(
    pkg: &Package,
    theme: &str,
    relic_id: &str,
    now: i64,
    select: &str,
    pool_config: Option<&RunPoolConfig>,
) -> String {
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme) else {
        return relic_id.to_string();
    };
    let Some(relics) = detail.list("Relics") else {
        return relic_id.to_string();
    };
    let prefix = format!("{relic_id}_");
    let mut variants: Vec<String> = Vec::new();
    for i in 0..relics.len() {
        let Some(entry) = relics.table(i) else {
            continue;
        };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        let Some(suffix) = key.strip_prefix(&prefix) else {
            continue;
        };
        if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
            variants.push(key.to_string());
        }
    }
    if variants.is_empty() {
        return relic_id.to_string();
    }
    variants.sort();
    let mut rng = SeededRng::new(seed(now, theme, select));
    let Some(picked) = pool_index(&mut rng, &variants, pool_config, PoolKind::BandVariant) else {
        return relic_id.to_string();
    };
    variants
        .get(picked.min(variants.len() - 1))
        .cloned()
        .unwrap_or_else(|| relic_id.to_string())
}

/// 分队 immediate_reward 落到 property（资源型物品 id 的后缀即资源名）。
fn apply_resource_gain(property: &mut Value, item_id: &str, amount: i64) {
    if amount == 0 {
        return;
    }
    let Some(obj) = property.as_object_mut() else {
        return;
    };
    let add_i64 = |obj: &mut Map<String, Value>, key: &str, amount: i64| {
        let cur = obj.get(key).and_then(Value::as_i64).unwrap_or(0);
        obj.insert(key.to_string(), json!(cur + amount));
    };
    if item_id.ends_with("_hpmax") {
        if let Some(hp) = obj.get("hp").and_then(Value::as_object).cloned() {
            let mut hp = hp;
            add_i64(&mut hp, "max", amount);
            obj.insert("hp".into(), Value::Object(hp));
        }
    } else if item_id.ends_with("_hp") {
        if let Some(hp) = obj.get("hp").and_then(Value::as_object).cloned() {
            let mut hp = hp;
            add_i64(&mut hp, "current", amount);
            add_i64(&mut hp, "max", amount);
            obj.insert("hp".into(), Value::Object(hp));
        }
    } else if item_id.ends_with("_population") {
        if let Some(pop) = obj.get("population").and_then(Value::as_object).cloned() {
            let mut pop = pop;
            add_i64(&mut pop, "max", amount);
            obj.insert("population".into(), Value::Object(pop));
        }
    } else if item_id.ends_with("_squad_capacity") {
        add_i64(obj, "capacity", amount);
    } else if item_id.ends_with("_gold") {
        add_i64(obj, "gold", amount);
    } else if item_id.ends_with("_exp") {
        add_i64(obj, "exp", amount);
    } else if item_id.ends_with("_shield") {
        add_i64(obj, "shield", amount);
    }
}

/// 下一个槽位号：r_0/r_1（藏品，官方抓包首件是 r_0）、t_1/t_2（招募券，官方首张是 t_1）。
fn next_slot_index<'a>(keys: impl Iterator<Item = &'a String>, prefix: &str, start: i64) -> String {
    let mut max: Option<i64> = None;
    for key in keys {
        let Some(rest) = key.strip_prefix(prefix) else {
            continue;
        };
        let Ok(num) = rest.parse::<i64>() else {
            continue;
        };
        max = Some(max.map_or(num, |cur: i64| cur.max(num)));
    }
    format!("{prefix}{}", max.map_or(start, |cur| cur + 1))
}

/// 从候选里按确定性顺序取 n 个不重复项。
fn pick_n(rng_seed: u64, candidates: &[String], n: usize) -> Vec<String> {
    if candidates.is_empty() || n == 0 {
        return Vec::new();
    }
    let mut pool = candidates.to_vec();
    let mut rng = SeededRng::new(rng_seed);
    // Fisher-Yates：确定性打乱后取前 n 个。
    for i in (1..pool.len()).rev() {
        let j = (rng.next_f64() * (i + 1) as f64) as usize;
        pool.swap(i, j.min(i));
    }
    pool.truncate(n.min(pool.len()));
    pool
}

// ---------------------------------------------------------------------------
// 模块初值
// ---------------------------------------------------------------------------

/// Modules.<theme> 的 current.module 初值。
///
/// 没有模块初值表：除 DicePredefines 外，所有模块字段在内容包里只有常量/候选池。
/// 形状照参考实现 modules/*.ts 的 toJSON 抄；数值能读 ModuleConsts 的就读包
/// （rogue_4 负重阈值 5/5、rogue_5 冻结费用档位数），读不到才用参考实现常量并注明。
fn module_state(
    pkg: &Package,
    theme: &str,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
    unlocked: Option<&Value>,
) -> Value {
    let Some(module) = pkg.record(RLV2_TABLE, RLV2_MODULES, theme) else {
        return json!({});
    };
    let mut out = Map::new();
    if module.table("SanCheck").is_some() {
        // 满灯火 100；官服抓包的 70 是难度灯火扣减（切片 172 不叠难度）。
        out.insert("san".into(), json!({ "sanity": 100 }));
    }
    if let Some(dice) = module.table("Dice") {
        // 官方 createGame 2/2：predefine 1 + 已解锁 outbuff 的 display_dice_point。
        let count = dice_predefine_count(&dice, mode, mode_grade, predefined)
            + unlocked_dice_points(pkg, theme, unlocked);
        out.insert("dice".into(), json!({ "id": "", "count": count }));
    }
    if module.table("Chaos").is_some() {
        // curMaxValue=4 来自参考实现（内容包只有 ChaosRanges 的 8/7/4 三档与 MaxChaosLevel=8，
        // 没有初值字段；先用参考实现值，等官服 createGame 抓包校正）。
        out.insert(
            "chaos".into(),
            json!({
                "value": 0,
                "level": 0,
                "curMaxValue": sami_chaos::initial_threshold(pkg, mode, mode_grade),
                "chaosList": [],
                "predict": "",
                "deltaChaos": { "dValue": 0, "preLevel": 0, "afterLevel": 0, "dChaos": [] },
                "lastBattleGain": 0,
            }),
        );
    }
    if module.table("TotemBuff").is_some() {
        out.insert(
            "totem".into(),
            json!({ "totemPiece": [], "predictTotemId": "" }),
        );
    }
    if module.table("Vision").is_some() {
        out.insert("vision".into(), json!({ "value": 0, "isMax": false }));
    }
    if let Some(fragment) = module.table("Fragment") {
        let limit = fragment.table("ModuleConsts")
            .and_then(|row| row.i64("LimitWeightThresholdValue")).unwrap_or(5);
        out.insert(
            "fragment".into(),
            json!({
                "totalWeight": 0,
                "limitWeight": limit,
                "overWeight": limit * 3 / 2,
                "fragments": {},
                "troopWeights": {},
                "troopCarry": [],
                "currInspiration": null,
            }),
        );
    }
    if module.table("Disaster").is_some() {
        out.insert(
            "disaster".into(),
            json!({ "curDisaster": null, "disperseStep": 0 }),
        );
    }
    if module.table("NodeUpgrade").is_some() {
        out.insert("nodeUpgrade".into(), json!({ "nodeTypeInfoMap": {} }));
    }
    if module.table("Copper").is_some() {
        out.insert("copper".into(), jiyuan_copper::projection());
    }
    if module.table("Wrath").is_some() {
        out.insert("wrath".into(), json!({ "wraths": [], "newWrath": -1 }));
    }
    if module.table("Sky").is_some() {
        out.insert("sky".into(), json!({"zones": {}}));
    }
    if module.table("GridZone").is_some() {
        out.insert(
            "gridZone".into(),
            json!({ "zones": {}, "stepRemain": 0, "needConfirmStepZero": false }),
        );
    }
    if module.table("Weather").is_some() {
        out.insert(
            "weather".into(),
            json!({
                "currentMain": "",
                "currentSub": "",
                "eye": "",
                "effectArea": {},
                "weatherStep": 0,
            }),
        );
    }
    if module.table("Scrap").is_some() {
        out.insert(
            "scrap".into(),
            json!({
                "activeVehicle": { "isWalk": true },
                "inventory": {},
                "limit": 10,
            }),
        );
    }
    Value::Object(out)
}

/// Dice 初始个数：DicePredefines 里 (ModeId, ModeGrade, PredefinedId) 对得上的行，缺失为 1。
fn dice_predefine_count(
    dice: &Record<'_>,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
) -> i64 {
    let Some(rows) = dice.list("DicePredefines") else {
        return 1;
    };
    let want = mode_id(mode);
    let predefined = predefined.unwrap_or("");
    for i in 0..rows.len() {
        let Some(row) = rows.table(i) else { continue };
        if row.i64("ModeId") != Some(want) {
            continue;
        }
        if row.i64("ModeGrade").unwrap_or(0) != mode_grade {
            continue;
        }
        if row.str("PredefinedId").unwrap_or("") != predefined {
            continue;
        }
        return row.i64("InitialDiceCount").unwrap_or(1);
    }
    1
}

/// outer.<theme>.buff.unlocked 里某外 buff 是否已解锁（值可能是 1 / true / 对象）。
fn buff_unlocked(unlocked: Option<&Value>, buff_id: &str) -> bool {
    let Some(map) = unlocked.and_then(Value::as_object) else {
        return false;
    };
    match map.get(buff_id) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(num)) => num.as_i64().unwrap_or(1) > 0,
        Some(_) => true,
    }
}

/// 已解锁外 buff 的 display_dice_point 总和（「命运认同」初始掷骰次数+1）。
///
/// 官方 createGame 2/2 与同账号快照：predefine 1 + outbuff_38/43 各 1 = 3。
/// 只有 rogue_2 有 Dice 模块，其成长树在 CustomizeData.Rl02.Developments。
fn unlocked_dice_points(pkg: &Package, theme: &str, unlocked: Option<&Value>) -> i64 {
    if theme != "rogue_2" {
        return 0;
    }
    let Some(map) = unlocked.and_then(Value::as_object) else {
        return 0;
    };
    if map.is_empty() {
        return 0;
    }
    let Some(root) = pkg.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable") else {
        return 0;
    };
    let Some(developments) = root
        .table("CustomizeData")
        .and_then(|customize| customize.table("Rl02"))
        .and_then(|rl02| rl02.list("Developments"))
    else {
        return 0;
    };
    let mut total = 0;
    for i in 0..developments.len() {
        let Some(row) = developments.table(i) else {
            continue;
        };
        let Some(node_id) = row.str("Key") else {
            continue;
        };
        if !buff_unlocked(unlocked, node_id) {
            continue;
        }
        let Some(value) = row.table("Value") else {
            continue;
        };
        let Some(display) = value.list("BuffDisplayInfo") else {
            continue;
        };
        for j in 0..display.len() {
            let Some(item) = display.table(j) else {
                continue;
            };
            if item.str("DisplayType") != Some("display_dice_point") {
                continue;
            }
            total += item.i64("DisplayNum").unwrap_or(0);
        }
    }
    total
}

// ---------------------------------------------------------------------------
// 事件与状态小工具
// ---------------------------------------------------------------------------

/// 开局支援场景 id：rogue_1 没有 ro 前缀（scene_startbuff_enter），其余 scene_ro<N>_startbuff_enter。
fn startbuff_scene(theme: &str) -> String {
    let num = theme.strip_prefix("rogue_").unwrap_or("1");
    if num == "1" {
        "scene_startbuff_enter".to_string()
    } else {
        format!("scene_ro{num}_startbuff_enter")
    }
}

/// 开局支援的三个选项：从该主题 choice_*startbuff_* 里确定性取 3 个（rogue_6 只取 1..6，
/// 与参考实现一致——它的基础支援选项就是 6 个）。
fn startbuff_choices(
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    now: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Value {
    let _ = pkg;
    let mut candidates: Vec<String> = Vec::new();
    if let Some(choices) = detail.list("Choices") {
        for i in 0..choices.len() {
            let Some(entry) = choices.table(i) else {
                continue;
            };
            let Some(key) = entry.str("Key") else {
                continue;
            };
            if !key.contains("startbuff") {
                continue;
            }
            if theme == "rogue_6" {
                let suffix = key.rsplit('_').next().unwrap_or("");
                match suffix.parse::<i64>() {
                    Ok(num) if num > 6 => continue,
                    Ok(_) => {}
                    Err(_) => continue,
                }
            }
            candidates.push(key.to_string());
        }
    }
    candidates.sort();
    let picked = pick_pool_n(
        seed(now, theme, "startbuff"),
        &candidates,
        3,
        pool_config,
        PoolKind::StartBuff,
    );
    let mut map = Map::new();
    for id in picked {
        map.insert(id, json!(1));
    }
    Value::Object(map)
}

// ---------------------------------------------------------------------------
// 战斗奖励领取与结束（切片 178）
// ---------------------------------------------------------------------------

const RLV2_ITEM_TYPE_ENUM: &str = "enum__Torappu_RoguelikeGameItemType";

/// 内容包 Items 字典里某件集成战略物品的类型枚举名（未收录 → None，按 NONE 处理）。
///
/// Items 是 Detail 上的 dict<string, RoguelikeGameItemData>，dtnext-data 只暴露 list 视图
/// （List 元素是 {Key, Value}），故逐行线性查找；每个主题最多 366 行，领取一次最多查 2 件。
fn roguelike_item_type(pkg: &Package, detail: &Record<'_>, item_id: &str) -> Option<String> {
    let list = detail.list("Items")?;
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else { continue };
        if entry.str("Key") != Some(item_id) {
            continue;
        }
        let value = entry.table("Value")?;
        let kind = value.i64("Type").unwrap_or(0);
        return pkg.enum_name(RLV2_ITEM_TYPE_ENUM, kind).map(str::to_string);
    }
    None
}

/// 玩家 property 子对象里的一个 i64 字段加值（字段缺失按 0）。
fn add_property_i64(player: &mut Value, key: &str, amount: i64) {
    if amount == 0 {
        return;
    }
    if let Some(obj) = player.get_mut("property").and_then(Value::as_object_mut) {
        let cur = obj.get(key).and_then(Value::as_i64).unwrap_or(0);
        obj.insert(key.to_string(), json!(cur.saturating_add(amount)));
    }
}

/// 玩家 property.hp 的 current/max 加值（先读后写，缺失子对象时不动）。
fn add_hp(player: &mut Value, key: &str, amount: i64) {
    if amount == 0 {
        return;
    }
    let Some(hp) = player
        .get("property")
        .and_then(|p| p.get("hp"))
        .and_then(Value::as_object)
        .cloned()
    else {
        return;
    };
    let mut hp = hp;
    let cur = hp.get(key).and_then(Value::as_i64).unwrap_or(0);
    hp.insert(key.to_string(), json!(cur.saturating_add(amount)));
    if let Some(prop) = player.get_mut("property").and_then(Value::as_object_mut) {
        prop.insert("hp".into(), Value::Object(hp));
    }
}

/// property.hp.current 夹到 hp.max（官方 addHp 之后 clampHpCurrent）。
fn clamp_hp_current(player: &mut Value) {
    let Some(hp) = player
        .get("property")
        .and_then(|p| p.get("hp"))
        .and_then(Value::as_object)
        .cloned()
    else {
        return;
    };
    let max = hp.get("max").and_then(Value::as_i64).unwrap_or(0);
    let cur = hp.get("current").and_then(Value::as_i64).unwrap_or(0);
    if cur > max {
        let mut hp = hp;
        hp.insert("current".into(), json!(max));
        if let Some(prop) = player.get_mut("property").and_then(Value::as_object_mut) {
            prop.insert("hp".into(), Value::Object(hp));
        }
    }
}

/// 当前对局背包 inventory 子对象（rlv2.current.inventory，缺失/坏形状时按官方空态补建）。
///
/// 注意：inv 与 player 是 current 下的兄弟节点（真实存档 current 键序为
/// player,record,map,inventory,game,troop,buff,module），不要写进 player 里。
fn inventory_obj(current: &Value) -> Value {
    match current.get("inventory") {
        Some(inv) if inv.is_object() => inv.clone(),
        _ => json!({}),
    }
}

/// 藏品类物品入账：inventory.relic 的槽位 r_0/r_1/...（官方首件是 r_0）。
fn add_inventory_relic(current: &mut Value, relic_id: &str, now: i64) {
    if relic_id.is_empty() {
        return;
    }
    let mut inv = inventory_obj(current);
    let mut relics = inv
        .get("relic")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let index = next_slot_index(relics.keys(), "r_", 0);
    relics.insert(
        index.clone(),
        json!({ "index": index, "id": relic_id, "count": 1, "ts": now }),
    );
    inv["relic"] = Value::Object(relics);
    current["inventory"] = inv;
}

fn count_exploration_item(state: &mut PlayerState, theme: &str, count: i64) {
    if matches!(theme, "rogue_1" | "rogue_6")
        && crate::ext::ext_get_i64(state, &["rlv2", "run", "exploring"]) == Some(1)
    {
        run_counter_add(state, &["items"], count);
    }
}

fn gain_exploration_relic(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    theme: &str,
    id: &str,
    now: i64,
) -> Result<(), RuleError> {
    if !id.is_empty() {
        add_inventory_relic(current, id, now);
        if theme == "rogue_2" && matches!(id, caerula_combat::SURVIVOR_CONTRACT | caerula_combat::BATTLE_KILL_RELIC) {
            caerula_combat::update_battle_layers(pkg, current, None);
        }
        if pkg.record(RLV2_TABLE, RLV2_DETAILS, theme).is_some_and(|detail| {
            roguelike_item_type(pkg, &detail, id).as_deref() == Some("RELIC")
        }) {
            collection::gain_item(state, pkg, now, "RELIC")?;
            if theme == "rogue_2" {
                caerula_progress::note_collectible(state, id)?;
                caerula_archive::gain_relic(state);
            }
        }
        count_exploration_item(state, theme, 1);
        if matches!(theme, "rogue_5" | "rogue_6") {
            run_counter_add(state, &["gainedRelics"], 1);
        }
        if theme == "rogue_5" && current["game"]["mode"] == "NORMAL" {
            run_counter_add(state, &["archive", "relic", id], 1);
        }
    }
    Ok(())
}

/// 机制物品计数（官方钥匙/战术道具/定制券等都记在 inventory.consumable[id]，有 0 下限）。
fn consumable_add(current: &mut Value, item_id: &str, count: i64) {
    if item_id.is_empty() || count == 0 {
        return;
    }
    let mut inv = inventory_obj(current);
    let mut consumable = inv
        .get("consumable")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let before = consumable.get(item_id).and_then(Value::as_i64).unwrap_or(0);
    consumable.insert(
        item_id.to_string(),
        json!(before.saturating_add(count).max(0)),
    );
    inv["consumable"] = Value::Object(consumable);
    current["inventory"] = inv;
}

/// 主动道具入账：官方商店抓包为 `inventory.trap` 单对象。
fn add_active_tool(current: &mut Value, item_id: &str, now: i64) {
    if item_id.is_empty() {
        return;
    }
    let mut inv = inventory_obj(current);
    inv["trap"] = json!({
        "index": item_id,
        "id": item_id,
        "count": 1,
        "ts": now,
    });
    current["inventory"] = inv;
}

/// 探索工具入账：`inventory.exploreTool` 的 e_0/e_1... 槽位（无官方商店样本，C）。
fn add_explore_tool(current: &mut Value, item_id: &str, count: i64, now: i64) {
    if item_id.is_empty() {
        return;
    }
    let mut inv = inventory_obj(current);
    let mut tools = inv
        .get("exploreTool")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let index = next_slot_index(tools.keys(), "e_", 0);
    tools.insert(
        index.clone(),
        json!({ "index": index, "id": item_id, "count": count, "ts": now }),
    );
    inv["exploreTool"] = Value::Object(tools);
    current["inventory"] = inv;
}
