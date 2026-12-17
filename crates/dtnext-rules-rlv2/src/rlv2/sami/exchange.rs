//! 萨米「失与得」的选择、交换档位及场景回执。
use super::super::*;

const EXCHANGE: &[&str] = &["rlv2", "run", "sami", "exchange"];

pub(in crate::rlv2) fn grant_trade_hope(pkg: &Package, current: &Value, player: &mut Value, trigger: &str) {
    let id = "rogue_3_relic_explore_2";
    if !blackstream_mechanics::has_relic(current, id) {
        return;
    }
    let amount: i64 = relic_buffs(pkg, "rogue_3", id).into_iter().flatten()
        .filter(|buff| buff.key == trigger && buff.text("id").as_deref() == Some("rogue_3_population"))
        .filter_map(|buff| buff.num("count"))
        .map(|count| count as i64)
        .sum();
    if amount > 0 {
        let max = &mut player["property"]["population"]["max"];
        *max = json!(max.as_i64().unwrap_or(0).saturating_add(amount));
    }
}

fn kind(current: &Value, detail: &Record<'_>, slot: &str, totem: bool) -> Option<i64> {
    let id = if totem {
        current
            .pointer("/module/totem/totemPiece")?
            .as_array()?
            .iter()
            .find(|piece| {
                piece["index"].as_str() == Some(slot) && piece["used"].as_bool() != Some(true)
            })?["id"]
            .as_str()?
    } else {
        current["inventory"]["relic"].get(slot)?["id"].as_str()?
    };
    let item = scrap::row(detail, "Items", id)?;
    if item.bool("CanSacrifice") != Some(true)
        || item.i64("Type") != Some(if totem { 25 } else { 9 })
    {
        return None;
    }
    item.i64("Rarity").filter(|rarity| (2..=4).contains(rarity))
}

pub(in crate::rlv2) fn is_exchange(choice: &str) -> bool {
    matches!(
        choice,
        "choice_ro3_sacrifice1_1" | "choice_ro3_sacrifice1a_1" | "choice_ro3_sacrifice2_1"
    )
}

pub(in crate::rlv2) fn allowed(current: &Value, detail: &Record<'_>, choice: &str) -> bool {
    if !is_exchange(choice) {
        return true;
    }
    if choice == "choice_ro3_sacrifice2_1" {
        current["module"]["totem"]["totemPiece"]
            .as_array()
            .is_some_and(|pieces| {
                pieces
                    .iter()
                    .filter_map(|piece| piece["index"].as_str())
                    .any(|slot| kind(current, detail, slot, true).is_some())
            })
    } else {
        blackstream_relics::instances(current)
            .any(|(slot, _)| kind(current, detail, slot, false).is_some())
    }
}

pub(in crate::rlv2) fn enqueue(
    state: &mut PlayerState,
    origin: &Value,
    choice: &str,
) -> Result<Value, RuleError> {
    let family = choice
        .strip_prefix("choice_")
        .and_then(|id| id.strip_suffix("_1"))
        .ok_or_else(|| RuleError::internal("失与得选项缺少事件族"))?;
    if origin["content"]["scene"]["id"].as_str() != Some(format!("scene_{family}_enter").as_str()) {
        return Err(RuleError::bad_request("失与得选项与当前场景不符"));
    }
    let seq = next_event_index(state)?;
    let index = format!("e_{seq}");
    crate::ext::ext_set(
        state,
        EXCHANGE,
        json!({"family":family,"index":index,"origin":origin}),
    )?;
    set_event_seq(state, seq + 1)?;
    Ok(
        json!({"index":index,"type":"SACRIFICE","content":{"sacrifice":{
            "type": if family == "ro3_sacrifice2" { 1 } else { 0 },"priceId":"","cost":0
        }}}),
    )
}

pub(in crate::rlv2) fn resolve(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    choice: Option<&str>,
    leave: bool,
) -> Result<Vec<Value>, RuleError> {
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的探索"))?;
    let mut player = current["player"].clone();
    let pending = player["pending"]
        .as_array_mut()
        .ok_or_else(|| RuleError::bad_request("当前不在失与得"))?;
    let exchange = crate::ext::ext_get(state, EXCHANGE)
        .filter(|exchange| {
            pending.first().is_some_and(|event| {
                event["type"].as_str() == Some("SACRIFICE") && event["index"] == exchange["index"]
            })
        })
        .ok_or_else(|| RuleError::bad_request("当前没有待处理的交换"))?;
    let mut scene = exchange["origin"].clone();
    if !leave {
        let family = exchange["family"]
            .as_str()
            .ok_or_else(|| RuleError::internal("交换场景缺失"))?;
        let detail = pkg
            .record(RLV2_TABLE, RLV2_DETAILS, super::super::sami_story::THEME)
            .ok_or_else(|| RuleError::internal("萨米主题缺失"))?;
        let totem = family == "ro3_sacrifice2";
        let slot = choice.ok_or_else(|| RuleError::bad_request("请选择交换物品"))?;
        let rarity = kind(&current, &detail, slot, totem)
            .ok_or_else(|| RuleError::bad_request("该物品无法交换"))?;
        if totem {
            if let Some(piece) = current["module"]["totem"]["totemPiece"]
                .as_array_mut()
                .and_then(|pieces| {
                    pieces
                        .iter_mut()
                        .find(|piece| piece["index"].as_str() == Some(slot))
                })
            {
                piece["used"] = json!(true);
            }
            state.set_value(
                &["rlv2", "current", "module", "totem"],
                current["module"]["totem"].clone(),
            )?;
        } else {
            current["inventory"]["relic"]
                .as_object_mut()
                .ok_or_else(|| RuleError::internal("收藏品库存缺失"))?
                .remove(slot);
            state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", slot])?;
        }
        let scene_id = format!("scene_{family}_{}", rarity - 1);
        scene["content"]["scene"] =
            super::super::choice::pinned_scene_content(&detail, &current, &current["player"], &scene_id);
        grant_trade_hope(pkg, &current, &mut player, "gift_on_sacrifice");
        run_counter_add(state, &["samiExchange"], 1);
        if totem {
            super::super::sami_chaos::record_changes(state, pkg, &current, now)?;
        }
    }
    player["pending"][0] = scene;
    crate::ext::ext_remove(state, EXCHANGE)?;
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(Vec::new())
}

pub(in crate::rlv2) fn scene_options(scene: &str) -> Option<Vec<String>> {
    let (family, step) = scene.strip_prefix("scene_")?.rsplit_once('_')?;
    if !matches!(
        family,
        "ro3_sacrifice1" | "ro3_sacrifice1a" | "ro3_sacrifice2"
    ) {
        return None;
    }
    let options: &[u8] = match step {
        "enter" => &[1, 5, 12, 13, 14],
        "1" => &[2, 3, 4],
        "2" => &[6, 7, 8],
        "3" => &[9, 10, 11],
        "7" => &[15],
        "8" => &[16],
        _ => return Some(vec!["choice_leave".into()]),
    };
    Some(
        options
            .iter()
            .map(|n| format!("choice_{family}_{n}"))
            .collect(),
    )
}

pub(in crate::rlv2) fn choice_condition(current: &Value, choice: &str) -> Option<bool> {
    let (family, step) = choice.strip_prefix("choice_")?.rsplit_once('_')?;
    if !matches!(
        family,
        "ro3_sacrifice1" | "ro3_sacrifice1a" | "ro3_sacrifice2"
    ) {
        return None;
    }
    let level = current["module"]["chaos"]["level"].as_i64().unwrap_or(0);
    match step {
        "3" | "4" | "7" | "8" | "10" | "11" => Some(level >= 3),
        "12" => Some((5..=6).contains(&level)),
        "13" => Some(level >= 7),
        "14" => Some(
            !current["module"]["totem"]["totemPiece"]
                .as_array()
                .is_some_and(|pieces| {
                    pieces.iter().any(|piece| {
                        piece["used"].as_bool() != Some(true)
                            && matches!(
                                piece["id"].as_str(),
                                Some("rogue_3_totem_boss2_a" | "rogue_3_totem_boss2_b")
                            )
                    })
                }),
        ),
        _ => None,
    }
}

pub(in crate::rlv2) fn reward(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    choice: &str,
    now: i64,
) -> Option<Vec<(String, i64)>> {
    let (family, step) = choice.strip_prefix("choice_")?.rsplit_once('_')?;
    if !matches!(
        family,
        "ro3_sacrifice1" | "ro3_sacrifice1a" | "ro3_sacrifice2"
    ) {
        return None;
    }
    let mut rng = SeededRng::new(seed(now, super::super::sami_story::THEME, choice));
    if family == "ro3_sacrifice1a" {
        let amount = match step {
            "3" => Some(("hp", if rng_chance(&mut rng, 0.5) { 3 } else { 5 })),
            "7" => Some(("hp", if rng_chance(&mut rng, 0.5) { 4 } else { 8 })),
            "10" => Some(("hp", if rng_chance(&mut rng, 0.5) { 1 } else { 12 })),
            "4" => Some(("gold", if rng_chance(&mut rng, 0.7) { 9 } else { 0 })),
            "8" => Some(("gold", if rng_chance(&mut rng, 0.5) { 16 } else { 0 })),
            "11" => Some(("gold", if rng_chance(&mut rng, 0.15) { 30 } else { 0 })),
            _ => None,
        };
        if let Some((item, count)) = amount {
            return Some(if count > 0 {
                vec![(format!("rogue_3_{item}"), count)]
            } else {
                Vec::new()
            });
        }
    }
    let rarity = match step {
        "2" => 2,
        "6" => 3,
        "9" => 4,
        _ => return None,
    };
    let totem = family == "ro3_sacrifice2";
    let mut ids = if totem {
        item_pool(detail, super::super::sami_story::THEME, "totem")
    } else {
        super::super::sami_chaos::relic_pool(state, detail, current, now)
    };
    ids.retain(|id| {
        !id.contains("_boss")
            && !blackstream_mechanics::has_relic(current, id)
            && scrap::row(detail, "Items", id).is_some_and(|row| {
                row.i64("Rarity") == Some(rarity) && row.bool("CanSacrifice") == Some(true)
            })
    });
    Some(if ids.is_empty() {
        Vec::new()
    } else {
        vec![(ids[rng_below(&mut rng, ids.len())].clone(), 1)]
    })
}

pub(in crate::rlv2) fn battle_stage(detail: &Record<'_>, choice: &str, now: i64) -> Option<String> {
    let (family, step) = choice.strip_prefix("choice_")?.rsplit_once('_')?;
    if !matches!(
        family,
        "ro3_sacrifice1" | "ro3_sacrifice1a" | "ro3_sacrifice2"
    ) {
        return None;
    }
    let floor = match step {
        "15" => 4,
        "16" => 5,
        _ => return None,
    };
    let stages = detail.list("Stages")?;
    let prefix = format!("ro3_e_{floor}_");
    let pool: Vec<_> = (0..stages.len())
        .filter_map(|i| stages.table(i)?.str("Key"))
        .filter(|id| id.starts_with(&prefix))
        .collect();
    if pool.is_empty() {
        return None;
    }
    let mut rng = SeededRng::new(seed(now, super::super::sami_story::THEME, choice));
    Some(pool[rng_below(&mut rng, pool.len())].to_owned())
}
