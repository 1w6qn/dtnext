use super::*;
use crate::economy::{ResourceQuote, SpendKind};
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::scene::ChoiceRow;

const TRADE: &[&str] = &["rlv2", "run", "copperExchange"];
const FLOWER_BAND: &str = "rogue_5_band_21";

fn family(id: &str) -> Option<(&str, &str)> {
    let (family, step) = id.rsplit_once('_')?;
    matches!(family, "ro5_swpp" | "ro5_swpp1").then_some((family, step))
}

pub(crate) fn menu(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    let (family, step) = family(scene.strip_prefix("scene_")?)?;
    if detail.dict_record("ChoiceScenes", scene)?.str("Title") != Some("天圆地方") {
        return None;
    }
    let keys: &[u8] = match step {
        "enter" => &[1, 5],
        "1" | "101" | "102" | "103" | "104" => &[6, 5],
        "13" | "105" | "107" | "108" | "109" => &[13, 122, 5],
        "17" | "106" | "110" | "111" | "112" => &[16, 5],
        "21" | "113" | "114" | "115" | "116" => &[19, 5],
        "5" => return Some(vec!["choice_leave".into()]),
        _ => return None,
    };
    keys.iter().map(|key| {
        let id = format!("choice_{family}_{key}");
        detail.dict_record("Choices", &id)?;
        Some(id)
    }).collect()
}

fn fee(row: &ChoiceRow) -> Option<i64> {
    row.description.strip_prefix("消耗<@ro5.lose>")?.split_once("</>目标生命值")?.0
        .parse().ok().filter(|amount| *amount > 0)
}

pub(crate) fn available(detail: &Record<'_>, current: &Value, player: &Value, row: &ChoiceRow) -> bool {
    fee(row).is_some_and(|cost| player["property"]["hp"]["current"].i64_or_zero() > cost)
        && (!row.id.ends_with("_122") || current["inventory"]["relic"].object_values().any(|item| {
            item["id"].as_str().is_some_and(|id| content::normal_band_id(detail, id) == FLOWER_BAND)
        }))
        && current["module"]["copper"]["bag"].object_values().any(|coin| {
            coin["id"].as_str().is_some_and(|id| common::sacrifice_rarity(detail, id, 40).is_some())
        })
}

pub(crate) fn prompt(state: &mut PlayerState, scene: &Value, row: &ChoiceRow) -> RuleResult<Value> {
    let amount = fee(row).or_internal("筹谋缺少生命交换价格")?;
    let seq = next_event_index(state)?;
    let event = pending_event("SACRIFICE", seq, json!({
        "sacrifice": {"type": 2, "priceId": "rogue_5_hp", "cost": amount}
    }));
    ext_set(state, TRADE, json!({"index":event["index"], "origin":scene, "choice":row.id}))?;
    Ok(event)
}

// 《藏钱木盒》的交换分档与商店标价不同。同一分档内无实测权重时等权抽取。
fn tier(id: &str, rarity: i64) -> i64 {
    match id.strip_prefix("rogue_5_copper_").and_then(|id| id.rsplit_once('_')).map(|p| p.0) {
        Some("R_09" | "R_14" | "R_15" | "F_10" | "F_11") => 4,
        Some("R_10" | "F_09" | "F_12" | "F_13" | "F_14") => 3,
        _ => rarity,
    }
}

fn random_offer(
    state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value,
    id: &str, rarity: i64, seed: &str,
) -> RuleResult<String> {
    let options = bag::coin_candidates(pkg, detail, current).into_iter()
        .filter(|(key, rank)| tier(key, *rank) == rarity && !key.starts_with("rogue_5_copper_P_")
            && key.rsplit_once('_').map(|p| p.0) != id.rsplit_once('_').map(|p| p.0))
        .collect::<Vec<_>>();
    let mut rng = SeededRng::new(random::keyed(state, current, "copper-exchange", seed));
    RuleError::reject_if(options.is_empty(), "当前没有同档可交换通宝")?;
    Ok(options[rng_below(&mut rng, options.len())].0.to_owned())
}

fn upgrade_offer(
    detail: &Record<'_>, family: &str, id: &str, round: usize,
) -> RuleResult<Option<(String, Vec<(String, String)>)>> {
    let Some((source, gild)) = id.strip_prefix("rogue_5_copper_U_").and_then(|s| s.split_once('_')) else {
        return Ok(None);
    };
    let (base, variants): (usize, &[u8]) = match source {
        "1" => (4, &[2]),
        "3" => (7, &[4]),
        "5" => (8, &[6]),
        "7" => (9, &[8, 9]),
        _ => return Ok(None),
    };
    // 原包按五档价格分别列出每种品相的升级选项，后七种品相在内容拓展时追加。
    let reference = format!("scene_{family}_{base}");
    let text = detail.dict_record("ChoiceScenes", &reference).and_then(|r| r.nonempty_str("Description"))
        .or_internal("筹谋升级场景缺失")?;
    let prefix = format!("scene_{family}_");
    let mut scenes: Vec<usize> = dtnext_data::record::key_values(detail.list("ChoiceScenes"))
        .filter(|(_, row)| row.str("Description") == Some(text))
        .filter_map(|(key, _)| key.strip_prefix(&prefix)?.parse().ok()).collect();
    scenes.sort_unstable();
    let gild_index = "abcdefghijk".find(gild).or_internal("筹谋升级通宝缺少品相")?;
    let offset = if gild_index < 4 { round * 4 + gild_index } else { 20 + round * 7 + gild_index - 4 };
    let scene = format!("{prefix}{}", scenes.get(offset).or_internal("筹谋升级场景未配置")?);
    let prefix = format!("choice_{family}_");
    let mut grants = Vec::new();
    for n in variants {
        let reward = format!("rogue_5_copper_U_{n}_{gild}");
        detail.dict_record("Items", &reward).or_internal("筹谋升级通宝不在原包")?;
        let mut matches: Vec<usize> = dtnext_data::record::key_values(detail.list("Choices"))
            .filter(|(_, row)| row.table("DisplayData").and_then(|d| d.str("ItemId")) == Some(reward.as_str()))
            .filter_map(|(key, _)| key.strip_prefix(&prefix)?.parse().ok()).collect();
        matches.sort_unstable();
        let number = matches.get(round).or_internal("筹谋升级缺少领取选项")?;
        grants.push((format!("{prefix}{number}"), reward));
    }
    Ok(Some((scene, grants)))
}

pub(crate) fn resolve(
    state: &mut PlayerState, pkg: &Package, now: i64, choice: Option<&str>, leave: bool,
) -> RuleResult<Vec<Value>> {
    let mut current = common::require_current(state)?;
    let event = &current["player"]["pending"][0];
    let trade = ext_get(state, TRADE).filter(|t| t["index"] == event["index"])
        .or_bad_request("当前没有可处理的筹谋交换")?;
    if leave {
        current["player"]["pending"][0] = trade["origin"].clone();
        ext_remove(state, TRADE)?;
    } else {
        let index = choice.or_bad_request("请选择要交换的通宝")?;
        let id = current["module"]["copper"]["bag"][index]["id"].as_str().or_bad_request("通宝不存在")?;
        let detail = common::theme_detail(pkg, THEME)?;
        let rarity = common::sacrifice_rarity(&detail, id, 40).or_bad_request("通宝不可交换")?;
        let rarity = tier(id, rarity);
        let (family, step) = trade["choice"].as_str().and_then(|s| s.strip_prefix("choice_")).and_then(family)
            .or_internal("筹谋交换来源缺失")?;
        let (round, scenes, options) = match step {
            "1" => (0, [2, 6, 3], [2, 3, 31]),
            "6" | "122" => (1, [10, 11, 12], [11, 12, 32]),
            "13" => (2, [14, 15, 16], [14, 15, 33]),
            "16" => (3, [18, 19, 20], [17, 18, 34]),
            "19" => (4, [22, 23, 24], [20, 21, 35]),
            _ => return Err(RuleError::bad_request("当前不是掷钱选项")),
        };
        let rank = usize::try_from(rarity - 2).ok().filter(|i| *i < options.len()).or_internal("筹谋档位无效")?;
        let (scene, grants) = if let Some(upgrade) = upgrade_offer(&detail, family, id, round)? {
            upgrade
        } else {
            let seed = format!("{}|{index}", event["index"]);
            let reward = random_offer(state, pkg, &detail, &current, id, rarity, &seed)?;
            let scene = format!("scene_{family}_{}", scenes[rank]);
            (scene, vec![(format!("choice_{family}_{}", options[rank]), reward)])
        };
        detail.dict_record("ChoiceScenes", &scene).or_internal("筹谋交换结果场景缺失")?;
        let mut menu = crate::encounter::SceneMenu::default();
        for (key, reward) in grants {
            let next = detail.dict_record("Choices", &key).and_then(|r| r.nonempty_str("NextSceneId"))
                .or_internal("筹谋缺少续幕")?;
            self::menu(&detail, next).or_internal("筹谋续幕缺少菜单")?;
            menu.insert(key, true, vec![json!({"id":reward,"type":"ITEM","count":1})]);
        }
        let result = pending_event("SCENE", next_event_index(state)?, json!({"scene":menu.finish(&scene)}));
        let cost = event["content"]["sacrifice"]["cost"].as_i64().or_internal("筹谋费用缺失")?;
        let mut player = current["player"].take();
        ResourceQuote::single(SpendKind::Hp { keep_one: true }, cost)
            .and_then(|quote| quote.pay_parts(&mut player, &mut current))
            .map_err(|_| RuleError::bad_request("筹谋所需目标生命不足"))?;
        run_counter_add(state, &["hpSpent"], cost);
        crate::collection::nonbattle_hp_loss(state, THEME, cost);
        if crate::rogue_5_battle::record_hp_cost(pkg, &mut current, cost) {
            state.save_part("inventory", &current["inventory"])?;
        }
        ext_set(state, TRADE, json!({
            "index":result["index"],"slot":index,"flower":step == "122",
        }))?;
        player["pending"][0] = result;
        current["player"] = player;
    }
    state.save_part("player", current["player"].take())?;
    crate::endbook::note_current_scene(state, pkg, now)?;
    Ok(Vec::new())
}

pub(crate) fn pickup(
    state: &mut PlayerState, pkg: &crate::Context<'_>, event: &Value, row: &ChoiceRow, now: i64,
) -> RuleResult<Option<String>> {
    if !row.id.starts_with("choice_ro5_swpp") { return Ok(None); }
    let Some(trade) = ext_get(state, TRADE).filter(|t| t["index"] == event["index"]) else {
        return Ok(None);
    };
    let index = trade["slot"].as_str().or_internal("筹谋缺少交换位置")?;
    let id = event["content"]["scene"]["choiceAdditional"][&row.id]["rewards"][0]["id"].as_str()
        .or_bad_request("该通宝不在本次交换候选中")?;
    let mut current = common::require_current(state)?;
    let module = document(pkg, "Copper").or_internal("通宝数据缺失")?;
    let coins = records(&module, "CopperData");
    let mut pending = PendingQueue::take(&mut current["player"]);
    pending.pop_front("SCENE")?;
    pending.install(&mut current["player"]);
    command::replace_coin(state, pkg, &mut current, now, &coins, index, id)?;
    let mut scene = crate::choice::pinned_scene_content_native(
        pkg, &common::theme_detail(pkg, THEME)?, &current, &current["player"], &row.next_scene,
    )?;
    // 费用阶梯随节点待办一起持久化。花团锦簇第三次选定专属费用后，本节点一直保留该档。
    if trade["flower"] == true {
        for field in ["choices", "choiceAdditional"] {
            if let Some(entries) = scene[field].as_object_mut() {
                entries.retain(|key, _| !key.ends_with("_13"));
            }
        }
    }
    let mut pending = PendingQueue::take(&mut current["player"]);
    pending.extend([pending_event("SCENE", next_event_index(state)?, json!({"scene":scene}))]);
    pending.resume(&mut current["player"]);
    ext_remove(state, TRADE)?;
    command::publish(state, pkg, current, now, &coins)?;
    Ok(Some(id.to_owned()))
}
