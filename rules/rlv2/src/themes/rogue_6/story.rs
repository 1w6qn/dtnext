mod battle;
mod islands;
mod options;
mod wish;

use islands::explorer_available;
pub(crate) use islands::{fate_marker, is_island, prepare_clues, register_island, stage_scene};
pub(crate) use options::{
    base_routes_unlocked, battle_event, filter_options, incident_battle_menu, lake_outcome,
    show_choice,
};
use wish::wish_scene;
pub(crate) use wish::{repair_wish_pending, saved_wish_reward, upgrade_wish};

use dtnext_rules_core::prelude::*;
use crate::{event_kind::INCIDENT, push};
use crate::*;

#[derive(Debug, Clone, Default)]
pub struct ExplorerBattleFacts {
    first_death: Option<(String, String)>,
    second_death: bool,
    excavated: bool,
}

pub(crate) use battle::{after_battle, battle_facts, battle_runes, extra_battle_reward};

const THEME: &str = "rogue_6";
fn expedition_ending_relic_from<'a>(detail: &Record<'a>) -> Option<&'a str> {
    let id = detail.table("GameConst")?.nonempty_str("ExpedEndingRelic")?;
    detail.dict_record("Items", id)?;
    detail.dict_record("Relics", id)?;
    Some(id)
}

pub(crate) fn expedition_ending_relic(pkg: &Package) -> Option<&str> {
    expedition_ending_relic_from(&pkg.rogue_detail(THEME)?)
}

pub(crate) fn has_expedition_ending_relic(pkg: &Package, current: &Value) -> bool {
    expedition_ending_relic(pkg).is_some_and(|id| content::has_relic_family(pkg, current, id))
}
pub(crate) const PILGRIMAGE: &str = "rogue_6_relic_final_7";
pub(crate) const PACT: &str = "rogue_6_relic_final_8";
pub(crate) const OMEN: &str = "rogue_6_relic_final_9";
pub(crate) const BLUEPRINT: &str = "rogue_6_relic_final_10";
const EXPLORER: &[&str] = &["rlv2", "run", "sunsetExplorer"];
const INFORMANT: &[&str] = &["rlv2", "run", "informantResolved"];
const RESCUE_SEEN: &[&str] = &["rlv2", "run", "sunsetRescueSeen"];
const AUTOPSY: &str = "ro6_t_12";
const ASH_PIT: &str = "ro6_s_1";
const ISLANDS: &[&str] = &["rlv2", "run", "sunsetNodes"];
const WEAKENINGS: &[&str] = &["rlv2", "run", "tuningRitual"];

const BATTLE: &[&str] = &["rlv2", "run", "gridStoryBattle"];

pub(crate) fn stage_ending(pkg: &Package, stage: &str, zone: i64, current: &Value) -> Option<&'static str> {
    match (zone, stage) {
        (1004, "ro6_b_4" | "ro6_b_4_b") if !continues(pkg, current) => Some("ro6_ending_1"),
        (1004, "ro6_b_5" | "ro6_b_5_b") if !continues(pkg, current) => Some("ro6_ending_2"),
        (1005, "ro6_b_6") if has_expedition_ending_relic(pkg, current) && !has_relic(current, PACT) => {
            Some("ro6_ending_3")
        }
        (1005, "ro6_b_7" | "ro6_b_7_b") if has_relic(current, PACT) => Some("ro6_ending_4"),
        _ => None,
    }
}

fn continues(pkg: &Package, current: &Value) -> bool {
    has_expedition_ending_relic(pkg, current) || has_relic(current, PACT)
}

pub(crate) fn notify_ending(player: &mut Value, ending: &str) -> Option<Value> {
    if player["toEnding"].as_str() == Some(ending) {
        return None;
    }
    player["toEnding"] = json!(ending);
    player["chgEnding"] = json!(true);
    Some(push::change_ending())
}

fn ritual_cost(choice: &str) -> Option<&'static str> {
    match choice {
        "choice_ro6_end3_3" => Some("rogue_6_relic_final_4"),
        "choice_ro6_end3_6" => Some("rogue_6_relic_final_6"),
        "choice_ro6_end3_9" => Some("rogue_6_relic_final_5"),
        "choice_ro6_end3_4" | "choice_ro6_end3_7" | "choice_ro6_end3_10" => {
            Some("rogue_6_relic_cargo_13")
        }
        _ => None,
    }
}

pub(crate) fn allowed(current: &Value, choice: &str) -> bool {
    let has = |id| has_relic(current, id);
    match choice {
        "choice_ro6_end1_1" => {
            current["player"]["property"]["gold"].i64_or_zero()
                >= 50
        }
        "choice_ro6_end2_5" => has(PACT),
        "choice_ro6_final1_8" | "choice_ro6_final1_10" => {
            current["player"]["property"]["gold"].i64_or_zero() >= 10
        }
        "choice_ro6_revive_1" => {
            current["player"]["property"]["hp"]["max"].i64_or_zero()
                >= 2
        }
        "choice_ro6_scout_1" | "choice_ro6_scout_3" => {
            current["troop"]["expedition"]
                .as_array()
                .is_none_or(Vec::is_empty)
                && current["troop"]["chars"].as_object().is_some_and(|chars| {
                    chars
                        .values()
                        .any(|ch| ch["type"].as_str() != Some(crate::mercenary::STATE))
                })
        }
        "choice_ro6_wish_3" | "choice_ro6_wish_8" => {
            current["player"]["property"]["gold"].i64_or_zero()
                >= 4
        }
        "choice_ro6_wish_6" | "choice_ro6_wish_7" | "choice_ro6_wish_11" => {
            has("rogue_6_relic_legacy_113")
        }
        _ => ritual_cost(choice).is_none_or(has),
    }
}

pub(crate) fn queue_battle(
    state: &mut PlayerState,
    current: &mut Value,
    detail: &Record<'_>,
    stage: &str,
    seq: i64,
) -> RuleResult<Value> {
    RuleError::internal_if(detail.dict_record("Stages", stage).is_none(), "命运节点关卡不在内容包中")?;
    let CursorNode { zone_key: zone, index: node, .. } =
        cursor_node(current).or_internal("命运节点位置缺失")?;
    let map_node = &mut current["map"]["zones"][&zone]["nodes"][&node];
    map_node["stage"] = json!(stage);
    map_node["visibility"] = json!(0);
    if matches!(stage, "ro6_b_5" | "ro6_b_5_b") {
        map_node["type"] = json!(4);
        map_node["zone_end"] = json!(true);
    }
    let index = format!("e_{seq}");
    crate::ext::ext_set(state, BATTLE, json!(index))?;
    Ok(json!({"index":index,"type":"BATTLE","content":{"battle":{"state":0}}}))
}

pub(crate) struct StoryChange {
    pub(crate) events: Vec<Value>,
    pub(crate) pushes: Vec<Value>,
    pub(crate) map_changed: bool,
}

pub(crate) fn handles(choice: &str) -> bool {
    [
        "choice_ro6_end1_",
        "choice_ro6_end2_",
        "choice_ro6_end3_",
        "choice_ro6_end4_",
        "choice_ro6_bomb1_",
        "choice_ro6_end5_",
        "choice_ro6_chimera2_",
        "choice_ro6_revive_",
        "choice_ro6_wish_",
    ]
    .iter()
    .any(|prefix| choice.starts_with(prefix))
        || matches!(
            choice,
            "choice_ro6_sacrifice2_20" | "choice_ro6_sacrifice2_21" | "choice_ro6_scout_4"
        )
}

pub(crate) fn resolve(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
    choice: &str,
    next: &str,
    reward: &str,
    preview: Option<&str>,
) -> RuleResult<StoryChange> {
    RuleError::reject_if(!allowed(current, choice), "不满足命运节点的选项条件")?;
    let mut out = StoryChange {
        events: Vec::new(),
        pushes: Vec::new(),
        map_changed: false,
    };
    if let Some(cost) = ritual_cost(choice) {
        let slot = current["inventory"]["relic"].as_object()
            .and_then(|items| {
                items
                    .iter()
                    .find(|(_, item)| item.field_str("id") == Some(cost))
            }).map(|(slot, _)| slot.clone()).or_bad_request("缺少仪式所需收藏品")?;
        current["inventory"]["relic"]
            .as_object_mut()
            .expect("validated relic inventory")
            .remove(&slot);
        state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", &slot])?;
        if !reward.is_empty() {
            let mut path = WEAKENINGS.to_vec();
            path.push(reward);
            crate::ext::ext_set_i64(state, &path, 1)?;
        }
    }
    let stage = match choice {
        "choice_ro6_end2_3" => Some("ro6_b_5"),
        "choice_ro6_end2_6" => Some("ro6_b_5_b"),
        "choice_ro6_end4_3" => Some(ASH_PIT),
        _ => None,
    };
    if let Some(stage) = stage {
        RuleError::reject_if(stage == ASH_PIT && !explorer_available(state, current), "探险者不在，不能进入灰坑")?;
        RuleError::reject_if(choice == "choice_ro6_end2_6" && !has_relic(current, PACT), "缺少祭日之契")?;
        let seq = next_event_index(state)?;
        out.events
            .push(queue_battle(state, current, detail, stage, seq)?);
        out.map_changed = true;
    } else {
        match choice {
            "choice_ro6_end2_1" | "choice_ro6_end2_4" | "choice_ro6_end2_7"
                if !continues(pkg, current) =>
            {
                out.pushes.extend(notify_ending(player, "ro6_ending_2"));
            }
            "choice_ro6_end2_2" | "choice_ro6_end4_2" => {
                let CursorNode { zone_key: zone, index: node, .. } = cursor_node(current)
                    .or_internal("命运节点位置缺失")?;
                let zone_id = current["map"]["zones"][&zone]["id"].as_str()
                    .or_internal("命运区域缺少 ID")?.to_owned();
                current["module"]["gridZone"]["zones"][&zone_id]["nodes"][&node]["state"] =
                    json!(1);
                if choice == "choice_ro6_end2_2" {
                    crate::rogue_6_mechanics::mark_fate(state, detail, current, &mut out.pushes)?;
                    out.map_changed = true;
                }
            }
            "choice_ro6_chimera2_1" => {
                let gold = player["property"]["gold"].i64_or_zero().max(0);
                add_property_i64(player, "gold", -gold);
                run_counter_add(state, &["goldSpent"], gold);
                out.pushes.extend(crate::rogue_6_relics::gain(state, pkg, detail, current, player, reward, now)?);
            }
            "choice_ro6_sacrifice2_20" => {
                let seed = crate::random::draw(state, current, "rogue_6.consume", choice)?;
                out.pushes.extend(scrap::consume_by_kind(pkg, current, scrap::Kind::Goods, 2, Some(seed))?);
                scrap::removal_delta(state, current)?;
            }
            "choice_ro6_sacrifice2_21" | "choice_ro6_end5_3" => {
                out.pushes.extend(crate::rogue_6_relics::gain(state, pkg, detail, current, player, reward, now)?);
            }
            "choice_ro6_end5_1" | "choice_ro6_end1_2" => {
                let tier = (choice == "choice_ro6_end5_1").then_some(4);
                let key = format!("story|{choice}|{}", player["cursor"]);
                let mut rng = super::reward_pools::rng(state, current, &key);
                let id = match preview {
                    Some(id) => id.to_owned(),
                    None => super::reward_pools::draw_relic(state, detail, current, tier, &mut rng)?,
                };
                out.pushes.extend(super::relics::gain(state, pkg, detail, current, player, &id, now)?);
            }
            "choice_ro6_revive_3" => {
                crate::ext::ext_set_i64(state, RESCUE_SEEN, 1)?;
            }
            "choice_ro6_revive_1" => {
                crate::ext::ext_set_i64(state, RESCUE_SEEN, 1)?;
                if crate::ext::ext_get_i64(state, EXPLORER) != Some(1) || has_relic(current, OMEN) {
                    return Err(RuleError::bad_request("当前没有走散的探险者可救援"));
                }
                let maximum = player["property"]["hp"]["max"].i64_or_zero();
                add_hp(player, "max", -(maximum / 2));
                clamp_hp_current(player);
                out.pushes.extend(crate::rogue_6_relics::gain(state, pkg, detail, current, player, OMEN, now)?);
            }
            "choice_ro6_end4_1" if !explorer_available(state, current) => {
                return Err(RuleError::bad_request("探险者不在，不能调查大红按钮"));
            }
            "choice_ro6_end1_1" => {
                add_property_i64(player, "gold", -50);
                run_counter_add(state, &["goldSpent"], 50);
                out.map_changed |=
                    crate::rogue_6_mechanics::mark_fate(state, detail, current, &mut out.pushes)?;
            }
            "choice_ro6_bomb1_1" => {
                let id = crate::rogue_6_effects::SANDBOX_ALPHA;
                if !has_relic(current, id) {
                    out.pushes.extend(crate::rogue_6_relics::gain(state, pkg, detail, current, player, id, now)?);
                }
            }
            "choice_ro6_bomb1_2" => {
                let seed = crate::random::draw(state, current, "rogue_6.vehicle", choice)?;
                let id = super::reward_pools::draw_scrap(pkg, detail, "rare_vehicle", &mut SeededRng::new(seed))?;
                out.pushes.extend(scrap::gain(state, pkg, current, &id, now)?);
            }
            choice if choice.starts_with("choice_ro6_wish_") => {
                let id = preview.or_bad_request("没有可兑现的无人商店奖励")?;
                out.pushes.extend(crate::rogue_6_relics::gain(state, pkg, detail, current, player, id, now)?);
            }
            _ => {}
        }
        if choice.starts_with("choice_ro6_bomb1_") {
            crate::ext::ext_set_i64(state, INFORMANT, 1)?;
        }
        if detail.dict_record("ChoiceScenes", next).is_some()
            && (crate::catalog::loaded(pkg)?.menus().get(next).is_some()
                || (next == "scene_ro6_wish_1" && wish_scene(detail, next)))
        {
            let seq = next_event_index(state)?;
            out.events
                .push(json!({"index":format!("e_{seq}"),"type":"SCENE","content":{
                    "scene":crate::events::choice::pinned_scene_content(crate::catalog::loaded(pkg)?.menus(), detail, current, player, next)?
                }}));
        }
    }
    Ok(out)
}

pub(crate) fn battle_started(state: &mut PlayerState) -> RuleResult {
    crate::ext::ext_remove(state, BATTLE)?;
    Ok(())
}
