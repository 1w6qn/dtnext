use dtnext_rules_core::prelude::*;
use crate::*;
use crate::rogue_3::story::THEME;

const EXCHANGE: &[&str] = &["rlv2", "run", "sami", "exchange"];
const TOTEM_FAMILY: &str = "ro3_sacrifice2";

pub(crate) fn grant_trade_hope(pkg: &Package, current: &Value, player: &mut Value, trigger: &str) {
    let id = "rogue_3_relic_explore_2";
    if !has_relic(current, id) {
        return;
    }
    let amount: i64 = relic_buffs(pkg, THEME, id).into_iter().flatten()
        .filter(|buff| buff.key == trigger && buff.text("id").as_deref() == Some("rogue_3_population"))
        .filter_map(|buff| buff.num("count"))
        .map(|count| count as i64)
        .sum();
    if amount > 0 {
        let max = &mut player["property"]["population"]["max"];
        *max = json!(max.as_i64().unwrap_or(0).saturating_add(amount));
    }
}

fn exchange_rarity(detail: &Record<'_>, instance: &Value, totem: bool) -> Option<i64> {
    if totem && (instance["used"] == true || !instance["index"].is_string()) {
        return None;
    }
    common::sacrifice_rarity(detail, instance["id"].as_str()?, if totem { 25 } else { 9 })
}

fn exchange_step<'a>(id: &'a str, prefix: &str) -> Option<(&'a str, &'a str)> {
    let (family, step) = id.strip_prefix(prefix)?.rsplit_once('_')?;
    matches!(family, "ro3_sacrifice1" | "ro3_sacrifice1a" | TOTEM_FAMILY).then_some((family, step))
}

pub(crate) fn is_exchange(choice: &str) -> bool {
    matches!(exchange_step(choice, "choice_"), Some((_, "1")))
}

pub(crate) fn allowed(current: &Value, detail: &Record<'_>, choice: &str) -> bool {
    if choice == "choice_ro3_sacrifice2_1" {
        current["module"]["totem"]["totemPiece"]
            .as_array()
            .is_some_and(|pieces| pieces.iter().any(|piece| exchange_rarity(detail, piece, true).is_some()))
    } else {
        rogue_6_relics::instances(current)
            .any(|(_, item)| exchange_rarity(detail, item, false).is_some())
    }
}

pub(crate) fn enqueue(
    state: &mut PlayerState,
    origin: &Value,
    choice: &str,
) -> RuleResult<Value> {
    let family = choice
        .strip_prefix("choice_").and_then(|id| id.strip_suffix("_1")).or_internal("失与得选项缺少事件族")?;
    if origin["content"]["scene"]["id"].as_str() != Some(format!("scene_{family}_enter").as_str()) {
        return Err(RuleError::bad_request("失与得选项与当前场景不符"));
    }
    let event = common::sacrifice_event(state, family == TOTEM_FAMILY, None)?;
    crate::ext::ext_set(
        state,
        EXCHANGE,
        json!({"family":family,"index":event["index"],"origin":origin}),
    )?;
    Ok(event)
}

pub(crate) fn resolve(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    choice: Option<&str>,
    leave: bool,
) -> RuleResult<Vec<Value>> {
    let mut current = state.get(&["rlv2", "current"]).or_bad_request("当前没有进行中的探索")?;
    let mut player = current["player"].take();
    let pending = player["pending"].as_array().or_bad_request("当前不在失与得")?;
    let mut exchange = crate::ext::ext_get(state, EXCHANGE)
        .filter(|exchange| {
            pending.first().is_some_and(|event| {
                event["type"].as_str() == Some("SACRIFICE") && event["index"] == exchange["index"]
            })
        }).or_bad_request("当前没有待处理的交换")?;
    let mut scene = exchange["origin"].take();
    if !leave {
        let family = exchange["family"].as_str().or_internal("交换场景缺失")?;
        let detail = pkg.rogue_detail(THEME).or_internal("萨米主题缺失")?;
        let totem = family == TOTEM_FAMILY;
        let slot = choice.or_bad_request("请选择交换物品")?;
        let unavailable = || RuleError::bad_request("该物品无法交换");
        let rarity = if totem {
            let piece = current["module"]["totem"]["totemPiece"]
                .as_array_mut()
                .and_then(|pieces| pieces.iter_mut().find(|piece| piece["index"] == slot))
                .ok_or_else(unavailable)?;
            let rarity = exchange_rarity(&detail, piece, true).ok_or_else(unavailable)?;
            piece["used"] = json!(true);
            state.set_value(
                &["rlv2", "current", "module", "totem"],
                &current["module"]["totem"],
            )?;
            rarity
        } else {
            let relics = current["inventory"]["relic"].as_object_mut().or_internal("收藏品库存缺失")?;
            let rarity = relics.get(slot).and_then(|item| exchange_rarity(&detail, item, false))
                .ok_or_else(unavailable)?;
            relics.remove(slot);
            state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", slot])?;
            rarity
        };
        let scene_id = format!("scene_{family}_{}", rarity - 1);
        scene["content"]["scene"] =
            crate::choice::pinned_scene_content_native(pkg, &detail, &current, &player, &scene_id)?;
        grant_trade_hope(pkg, &current, &mut player, "gift_on_sacrifice");
        run_counter_add(state, &["samiExchange"], 1);
        if totem {
            crate::rogue_3_chaos::record_changes(state, pkg, &current, now)?;
        }
    }
    let mut pending = crate::runtime::pending::PendingQueue::take(&mut player);
    pending.replace_at(0, scene);
    pending.install(&mut player);
    crate::ext::ext_remove(state, EXCHANGE)?;
    state.save_part("player", player)?;
    Ok(Vec::new())
}

pub(crate) fn scene_options(menus: crate::catalog::SceneMenus<'_>, detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    exchange_step(scene, "scene_")?;
    detail.dict_record("ChoiceScenes", scene)?;
    menus.get(scene).or_else(|| Some(vec!["choice_leave".into()]))
}

fn gold_chance(detail: &Record<'_>, id: &str) -> Option<(f64, i64)> {
    let text = detail.dict_record("Choices", id)?.str("Description")?;
    let (percent, reward) = text.strip_prefix("有<@ro3.lose>")?
        .split_once("%</>概率获得<@ro3.get>")?;
    let percent = percent.parse::<u32>().ok().filter(|&p| p <= 100)?;
    let amount = reward.strip_suffix("</>源石锭")?.parse::<i64>().ok().filter(|&n| n > 0)?;
    Some((f64::from(percent) / 100.0, amount))
}

fn hp_pair(detail: &Record<'_>, id: &str) -> Option<(i64, i64)> {
    let copy = detail.dict_record("Choices", id)?.str("Description")?;
    let (left, right) = copy.strip_prefix("回复<@ro3.get>")?.strip_suffix("</>目标生命")?
        .split_once("</>或<@ro3.get>")?;
    let left = left.parse::<i64>().ok().filter(|&amount| amount > 0)?;
    let right = right.parse::<i64>().ok().filter(|&amount| amount > 0)?;
    Some((left, right))
}

pub(crate) fn choice_condition(
    detail: &Record<'_>, current: &Value, choice: &str,
) -> Option<bool> {
    let (family, step) = exchange_step(choice, "choice_")?;
    let level = current["module"]["chaos"]["level"].i64_or_zero();
    if matches!(step, "3" | "4" | "7" | "8" | "10" | "11") {
        let required = detail.dict_record("Choices", choice)
            .and_then(|row| row.nonempty_str("LockedCoverDesc"))
            .and_then(|text| text.strip_prefix("（需要<@ro3.lose>")?.strip_suffix("</>坍缩等级）"))
            .and_then(|text| text.parse::<i64>().ok()).filter(|&value| value >= 0);
        let authored_reward = if family == "ro3_sacrifice1a" {
            if matches!(step, "3" | "7" | "10") {
                hp_pair(detail, choice).is_some()
            } else {
                gold_chance(detail, choice).is_some()
            }
        } else {
            true
        };
        return Some(authored_reward && required.is_some_and(|required| level >= required));
    }
    match step {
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

pub(crate) fn reward(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    choice: &str,
) -> Option<Vec<(String, i64)>> {
    let (family, step) = exchange_step(choice, "choice_")?;
    let key = format!("{choice}|{}", current["player"]["cursor"]);
    let mut rng = SeededRng::new(random::keyed(state, current, "sami-exchange", &key));
    if family == "ro3_sacrifice1a" {
        if matches!(step, "3" | "7" | "10") {
            let pair = hp_pair(detail, choice)?;
            // Same legacy local split and RNG; only the two quantities are
            // evidenced by the original copy.
            let amount = if rng_chance(&mut rng, 0.5) { pair.0 } else { pair.1 };
            return Some(vec![("rogue_3_hp".into(), amount)]);
        }
        if matches!(step, "4" | "8" | "11") {
            return Some(gold_chance(detail, choice)
                .filter(|(chance, _)| rng_chance(&mut rng, *chance))
                .map_or_else(Vec::new, |(_, count)| vec![("rogue_3_gold".into(), count)]));
        }
    }
    let rarity = match step {
        "2" => 2,
        "6" => 3,
        "9" => 4,
        _ => return None,
    };
    let mut ids = if family == TOTEM_FAMILY {
        item_pool(detail, THEME, "totem")
    } else {
        crate::archive::relics::pool(state, detail, current, THEME)
    };
    ids.retain(|id| {
        detail.dict_record("Items", id).is_some_and(|row| {
            row.i64("Rarity") == Some(rarity) && row.bool("CanSacrifice") == Some(true)
        })
    });
    Some(if ids.is_empty() {
        Vec::new()
    } else {
        vec![(ids[rng_below(&mut rng, ids.len())].clone(), 1)]
    })
}

pub(crate) fn battle_stage(
    state: &mut PlayerState, detail: &Record<'_>, current: &Value, choice: &str, event: &str,
) -> Option<String> {
    let (_, step) = exchange_step(choice, "choice_")?;
    let floor = match step {
        "15" => 4,
        "16" => 5,
        _ => return None,
    };
    let prefix = format!("ro3_e_{floor}_");
    let pool: Vec<_> = detail.records("Stages")
        .filter_map(|row| row.str("Key"))
        .filter(|id| id.starts_with(&prefix))
        .collect();
    if pool.is_empty() {
        return None;
    }
    let mut rng = SeededRng::new(random::keyed(state, current, "sami-exchange-stage", &format!("{event}|{choice}")));
    Some(pool[rng_below(&mut rng, pool.len())].to_owned())
}
