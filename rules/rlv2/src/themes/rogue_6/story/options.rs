use super::wish::{configure_wish, stock_wish, wish_pick_ids};
use super::*;

pub(crate) fn battle_event(state: &mut PlayerState) -> Option<String> {
    crate::ext::ext_get(state, BATTLE)?
        .as_str()
        .map(str::to_owned)
}

pub(crate) fn base_routes_unlocked(state: &mut PlayerState, current: &Value) -> bool {
    current["game"]["mode"].as_str() == Some("NORMAL")
        && crate::rogue_6_progress::has_clear(state, "NORMAL", "ro6_ending_1")
}

fn pilgrimage_unlocked(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    now: i64,
) -> bool {
    let Some(start) = detail.dict_record("Enrolls", "rogue_6_enroll_1")
        .and_then(|row| row.i64("EnrollTime"))
        .filter(|start| *start <= now)
    else {
        return false;
    };
    current["game"]["mode"].as_str() == Some("NORMAL")
        && crate::rogue_6_progress::has_clear_since(state, start)
}

pub(crate) fn incident_battle_menu(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    let (family, step) = scene.strip_prefix("scene_ro6_bat")?.split_once('_')?;
    let title = match family {
        "1" => "思乡心切",
        "2" => "划算买卖",
        "3" => "鸭托邦",
        "4" => "传奇团伙",
        "5" => "湖中仙女",
        _ => return None,
    };
    if detail.dict_record("ChoiceScenes", scene)?.str("Title") != Some(title) {
        return None;
    }
    let options: &[u8] = match (family, step) {
        ("1" | "2" | "5", "enter") => &[1, 2],
        ("3" | "4", "enter") => &[1, 2, 4],
        ("1" | "2" | "3" | "4", "1") => &[3],
        ("3" | "4", "2") | ("5", "3") => &[5],
        ("5", "1") => &[3, 4, 6],
        ("5", "5") => &[7, 4, 6],
        ("5", "6") => &[8, 4, 6],
        ("5", "7") => &[9],
        ("5", "8") => &[10],
        ("1" | "2", "2") | ("3" | "4", "3") | ("5", "2" | "4" | "9") => {
            return Some(vec!["choice_leave".into()]);
        }
        _ => return None,
    };
    Some(options.iter().map(|id| format!("choice_ro6_bat{family}_{id}")).collect())
}

pub(crate) fn lake_outcome(roll: u64) -> String {
    // PRTS 只列出第三次投币后的两个结果，没有公布权重。
    let outcomes = ["scene_ro6_bat5_7", "scene_ro6_bat5_8"];
    outcomes[rng_below(&mut SeededRng::new(roll), outcomes.len())].into()
}

pub(crate) fn show_choice(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    choice: &str,
    now: i64,
) -> bool {
    match choice {
        "choice_ro6_bat4_4" => current["player"]["property"]["gold"].i64_or_zero() > 50,
        "choice_ro6_normal2_1" => scrap::has_instance(current, "rogue_6_scrap_G_12"),
        "choice_ro6_normal5_3" => has_relic(current, crate::rogue_6_relics::SOURCE_KEY),
        "choice_ro6_final1_8" | "choice_ro6_final1_10" => {
            matches!(
                current["player"]["cursor"]["zone"].as_i64(),
                Some(1000 | 1001)
            ) && !has_relic(current, PILGRIMAGE)
                && pilgrimage_unlocked(state, detail, current, now)
        }
        "choice_ro6_scout_3" => {
            matches!(
                current["player"]["cursor"]["zone"].as_i64(),
                Some(1001..=1003)
            ) && expedition_ending_relic_from(detail).is_some_and(|id| !has_relic(current, id))
                && base_routes_unlocked(state, current)
        }
        "choice_ro6_end2_5" => has_relic(current, PACT),
        "choice_ro6_wish_6" | "choice_ro6_wish_7" | "choice_ro6_wish_11" => {
            has_relic(current, "rogue_6_relic_legacy_113")
        }
        "choice_ro6_end1_1" => {
            let fifth = &current["map"]["zones"]["1004"];
            fifth["id"].as_str().and_then(|id| fate_marker(detail, id)).is_some_and(|marker| {
                !fifth["nodes"].object_values().any(|node| {
                    node["attach"].array_items().any(|id| id.as_str() == Some(marker))
                })
            })
        }
        _ => true,
    }
}

pub(crate) fn filter_options(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    scene: &mut Value,
    now: i64,
) {
    let hidden: Vec<_> = scene["choices"]
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.keys())
        .filter(|id| !show_choice(state, detail, current, id, now)
            || !super::super::relics::exchange::show_scrap_exchange(state, pkg, current, id))
        .cloned()
        .collect();
    for id in hidden {
        if let Some(choices) = scene["choices"].as_object_mut() {
            choices.remove(&id);
        }
        if let Some(data) = scene["choiceAdditional"].as_object_mut() {
            data.remove(&id);
        }
    }
    if scene["id"]
        .as_str()
        .is_some_and(|id| id.starts_with("scene_ro6_sacrifice"))
    {
        let marked = cursor_node(current).is_some_and(|cursor| {
            cursor.node["attach"].as_array().is_some_and(|ids| {
                ids.iter()
                    .any(|id| id.as_str() == Some("rogue_6_bubble_06"))
            })
        });
        if marked
            && !has_relic(current, "rogue_6_relic_final_6")
            && scene["id"]
                .as_str()
                .is_some_and(|id| id.ends_with("_enter"))
        {
            let count = current["module"]["scrap"]["inventory"].object_values()
                .filter(|item| {
                    item["id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("rogue_6_scrap_G_"))
                })
                .count();
            scene["choices"]["choice_ro6_sacrifice2_20"] = json!(i64::from(count >= 2));
            scene["choiceAdditional"]["choice_ro6_sacrifice2_20"] = json!({"rewards":[]});
        }
    }
    for choice in ["choice_ro6_end5_1", "choice_ro6_bat5_10"] {
        if scene["choices"][choice] != 1 {
            continue;
        }
        let mut rng = super::super::reward_pools::rng(state, current, &format!("story|{choice}"));
        if let Ok(id) = super::super::reward_pools::draw_relic(state, detail, current, Some(4), &mut rng) {
            let id = crate::content::effective_relic_id(pkg, current, &id);
            scene["choiceAdditional"][choice] = json!({"rewards":[{"id":id,"count":1,"type":"ITEM"}]});
        } else {
            scene["choices"][choice] = json!(0);
            scene["choiceAdditional"][choice] = json!({"rewards":[]});
        }
    }
    if scene["id"].as_str().is_some_and(|stage| !wish_pick_ids(stage).is_empty()) {
        let key = format!("wish|{}|{}", current["player"]["cursor"], scene["id"]);
        stock_wish(state, detail, current, scene, &key);
        configure_wish(detail, current, scene);
    }
    if matches!(scene["id"].as_str(), Some("scene_ro6_end4_enter"))
        && !explorer_available(state, current)
    {
        scene["choices"]["choice_ro6_end4_1"] = json!(0);
    }
}
