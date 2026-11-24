//! RL06 命运所指：剧情选项和地图转战斗。
use super::*;

const BATTLE: &[&str] = &["rlv2", "run", "gridStoryBattle"];

pub(super) fn battle_event(state: &mut PlayerState) -> Option<String> {
    crate::ext::ext_get(state, BATTLE)?
        .as_str()
        .map(str::to_owned)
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

pub(super) fn allowed(current: &Value, choice: &str) -> bool {
    let has = |id| super::blackstream::has_relic(current, id);
    match choice {
        "choice_ro6_end1_1" => {
            current
                .pointer("/player/property/gold")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                >= 50
        }
        "choice_ro6_end2_5" => has("rogue_6_relic_final_8"),
        "choice_ro6_wish_3" | "choice_ro6_wish_8" => {
            current
                .pointer("/player/property/gold")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                >= 4
        }
        "choice_ro6_wish_6" | "choice_ro6_wish_7" | "choice_ro6_wish_11" => {
            has("rogue_6_relic_legacy_113")
        }
        _ => ritual_cost(choice).is_none_or(has),
    }
}

pub(super) fn scene_options(scene: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match scene {
        "scene_ro6_end1_enter" => ("end1", &[1, 2]),
        "scene_ro6_end2_enter" => ("end2", &[1, 2, 5]),
        "scene_ro6_end2_2" => ("end2", &[3]),
        "scene_ro6_end2_3" => ("end2", &[6]),
        "scene_ro6_end3_enter" => ("end3", &[1, 2]),
        "scene_ro6_end3_1" => ("end3", &[3, 4, 5]),
        "scene_ro6_end3_3" => ("end3", &[6, 7, 8]),
        "scene_ro6_end3_4" => ("end3", &[9, 10, 11]),
        "scene_ro6_end4_enter" => ("end4", &[1, 2]),
        "scene_ro6_end4_1" => ("end4", &[3]),
        "scene_ro6_bomb1_enter" => ("bomb1", &[1, 2, 3]),
        "scene_ro6_wish_enter" => ("wish", &[1, 2, 3, 6]),
        "scene_ro6_wish_2" => ("wish", &[4, 5, 7]),
        "scene_ro6_wish_3" => ("wish", &[9, 10, 11]),
        _ => return None,
    })
}

fn queue_battle(
    state: &mut PlayerState,
    current: &mut Value,
    detail: &Record<'_>,
    stage: &str,
    seq: i64,
) -> Result<Value, RuleError> {
    if scrap::row(detail, "Stages", stage).is_none() {
        return Err(RuleError::internal("命运节点关卡不在内容包中"));
    }
    let (zone, node, ..) =
        cursor_node_with_index(current).ok_or_else(|| RuleError::internal("命运节点位置缺失"))?;
    let map_node = &mut current["map"]["zones"][&zone]["nodes"][&node];
    map_node["stage"] = json!(stage);
    map_node["visibility"] = json!(0);
    if super::blackstream::ending_for_stage(stage).is_some() {
        map_node["type"] = json!(4);
        map_node["zone_end"] = json!(true);
    }
    let index = format!("e_{seq}");
    crate::ext::ext_set(state, BATTLE, json!(index))?;
    set_event_seq(state, seq + 1)?;
    Ok(json!({"index":index,"type":"BATTLE","content":{"battle":{"state":0}}}))
}

pub(super) struct StoryChange {
    pub(super) events: Vec<Value>,
    pub(super) pushes: Vec<Value>,
    pub(super) map_changed: bool,
}

pub(super) fn handles(choice: &str) -> bool {
    [
        "choice_ro6_end1_",
        "choice_ro6_end2_",
        "choice_ro6_end3_",
        "choice_ro6_end4_",
        "choice_ro6_bomb1_",
        "choice_ro6_wish_",
    ]
    .iter()
    .any(|prefix| choice.starts_with(prefix))
}

pub(super) fn resolve(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
    choice: &str,
    next: &str,
    reward: &str,
) -> Result<StoryChange, RuleError> {
    if !allowed(current, choice) {
        return Err(RuleError::bad_request("不满足命运节点的选项条件"));
    }
    let mut out = StoryChange {
        events: Vec::new(),
        pushes: Vec::new(),
        map_changed: false,
    };
    if let Some(cost) = ritual_cost(choice) {
        let slot = current
            .pointer("/inventory/relic")
            .and_then(Value::as_object)
            .and_then(|items| {
                items
                    .iter()
                    .find(|(_, item)| item.get("id").and_then(Value::as_str) == Some(cost))
            })
            .map(|(slot, _)| slot.clone())
            .ok_or_else(|| RuleError::bad_request("缺少仪式所需收藏品"))?;
        current["inventory"]["relic"]
            .as_object_mut()
            .expect("validated relic inventory")
            .remove(&slot);
        state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", &slot])?;
        if !reward.is_empty() {
            gain_exploration_relic(state, current, "rogue_6", reward, now);
        }
    }
    let stage = match choice {
        "choice_ro6_end2_3" => Some("ro6_b_5"),
        "choice_ro6_end2_6" => Some("ro6_b_5_b"),
        "choice_ro6_end4_3" => Some("ro6_s_1"),
        _ if matches!(next, "scene_ro6_end3_2" | "scene_ro6_end3_5") => Some("ro6_b_6"),
        _ => None,
    };
    if let Some(stage) = stage {
        let seq = next_event_index(state)?;
        out.events
            .push(queue_battle(state, current, detail, stage, seq)?);
        out.map_changed = true;
    } else {
        match choice {
            "choice_ro6_end1_1" => {
                add_property_i64(player, "gold", -50);
                run_counter_add(state, &["goldSpent"], 50);
                if let Some(push) = super::blackstream::mark_fate(state, current)? {
                    out.pushes.push(push);
                    out.map_changed = true;
                }
            }
            "choice_ro6_end1_2" => {
                reward_relic(state, pkg, detail, current, player, &mut out.pushes, now, choice, false)
            }
            "choice_ro6_bomb1_1" => {
                let id = super::blackstream_effects::SANDBOX_ALPHA;
                if !super::blackstream::has_relic(current, id) {
                    gain_exploration_relic(state, current, "rogue_6", id, now);
                }
            }
            "choice_ro6_bomb1_2" => {
                if let Some(id) =
                    scrap::random_id(pkg, |kind| kind == scrap::Kind::Move, now, choice)
                {
                    out.pushes
                        .extend(scrap::gain(state, pkg, current, &id, now)?);
                }
            }
            "choice_ro6_wish_3" | "choice_ro6_wish_8" => {
                add_property_i64(player, "gold", -4);
                run_counter_add(state, &["goldSpent"], 4);
            }
            choice if choice.starts_with("choice_ro6_wish_") => {
                let premium = !matches!(choice, "choice_ro6_wish_1" | "choice_ro6_wish_2");
                reward_relic(
                    state,
                    pkg,
                    detail,
                    current,
                    player,
                    &mut out.pushes,
                    now,
                    choice,
                    premium,
                );
            }
            _ => {}
        }
        if scene_options(next).is_some() {
            let seq = next_event_index(state)?;
            out.events
                .push(json!({"index":format!("e_{seq}"),"type":"SCENE","content":{
                    "scene":super::choice::pinned_scene_content(detail, current, player, next)
                }}));
            set_event_seq(state, seq + 1)?;
        }
    }
    Ok(out)
}

fn reward_relic(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    pushes: &mut Vec<Value>,
    now: i64,
    salt: &str,
    premium: bool,
) {
    let available = item_pool(detail, "rogue_6", "relic")
        .into_iter()
        .filter(|id| !super::blackstream::has_relic(current, id))
        .collect::<Vec<_>>();
    let preferred = available
        .iter()
        .filter(|id| {
            !premium
                || scrap::row(detail, "Items", id)
                    .and_then(|r| r.i64("Rarity"))
                    .is_some_and(|r| r >= 3)
        })
        .cloned()
        .collect::<Vec<_>>();
    let pool = if preferred.is_empty() {
        &available
    } else {
        &preferred
    };
    if let Some(id) = pick_n(seed(now, "rogue_6", salt), pool, 1).pop() {
        let id = super::blackstream_difficulty::gain_relic(state, pkg, current, player, &id, now);
        pushes.push(json!({"path":"rlv2GotRandRelic","payload":{"idList":[id]}}));
    } else {
        add_property_i64(player, "gold", 8);
    }
}

pub(super) fn battle_started(state: &mut PlayerState) -> Result<(), RuleError> {
    crate::ext::ext_remove(state, BATTLE)?;
    Ok(())
}
