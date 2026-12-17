use super::super::*;
use crate::ext::{ext_get, ext_get_i64, ext_remove, ext_set, ext_set_i64};

const THEME: &str = "rogue_2";
const EXCHANGE: &[&str] = &["rlv2", "run", "caerulaExchange"];
const DISPATCH: &[&str] = &["rlv2", "run", "caerulaDispatch"];
const EXCHANGE_CHOICE: &str = "choice_ro2_sacrifice_1";
const DISPATCH_CHOICE: &str = "choice_ro2_expedition_1";

pub(in crate::rlv2) fn encounter_relic(choice: &str, now: i64, event: &str) -> Option<&'static str> {
    if choice != "choice_ro2_1_1" {
        return None;
    }
    let mut rng = SeededRng::new(seed(now, THEME, &format!("tidewatcher|{event}")));
    Some(["rogue_2_relic_fight_38", "rogue_2_relic_fight_39"][rng_below(&mut rng, 2)])
}

pub(in crate::rlv2) fn project_terminal(
    state: &mut PlayerState,
    current: &Value,
    scene: &mut Value,
    event: &str,
    now: i64,
) {
    if scene["id"].as_str() != Some("scene_ro2_6_1") {
        return;
    }
    let cleared = super::super::caerula_archive::has_cleared(state, current);
    let mut rng = SeededRng::new(seed(now, THEME, &format!("terminal|{event}")));
    let hidden = ["choice_ro2_6_2", "choice_ro2_6_3", "choice_ro2_6_4", "choice_ro2_6_5"]
        [rng_below(&mut rng, 4)];
    for branch in ["choices", "choiceAdditional"] {
        if let Some(options) = scene[branch].as_object_mut() {
            options.retain(|id, _| if cleared { id != hidden } else { id == "choice_ro2_6_5" });
        }
    }
}

pub(in crate::rlv2) fn scene_options(scene: &str) -> Option<Vec<String>> {
    let choices: &[&str] = match scene {
        "scene_ro2_trade1_enter" => &["choice_ro2_trade1_1", "choice_ro2_trade1_2", "choice_ro2_trade1_3"],
        "scene_ro2_trade2_enter" => &["choice_ro2_trade2_1", "choice_ro2_trade2_2", "choice_ro2_trade2_3"],
        "scene_ro2_trade3_enter" => &["choice_ro2_trade3_1", "choice_ro2_trade3_2"],
        "scene_ro2_trade4_enter" => &[
            "choice_ro2_trade4_1", "choice_ro2_trade4_2", "choice_ro2_trade4_3", "choice_ro2_trade4_4",
        ],
        "scene_ro2_exchange_10" => &["choice_leave"],
        "scene_ro2_ent1_enter" => &["choice_ro2_ent1_1", "choice_ro2_ent1_8"],
        "scene_ro2_ent1_1" => &["choice_ro2_ent1_9", "choice_ro2_ent1_8"],
        "scene_ro2_ent1_2" => &["choice_ro2_ent1_2"],
        "scene_ro2_ent1_3" => &["choice_ro2_ent1_3"],
        "scene_ro2_ent1_4" => &["choice_ro2_ent1_4"],
        "scene_ro2_ent1_5" => &["choice_ro2_ent1_5"],
        "scene_ro2_ent1_6" => &["choice_ro2_ent1_6"],
        "scene_ro2_ent1_7" => &["choice_ro2_ent1_7"],
        "scene_ro2_ent1_8" => &["choice_ro2_ent1_10"],
        "scene_ro2_1_enter" => &["choice_ro2_1_1", "choice_ro2_1_2", "choice_ro2_1_3"],
        "scene_ro2_4_enter" => &["choice_ro2_4_1", "choice_ro2_4_2", "choice_ro2_4_3"],
        "scene_ro2_5_enter" => &["choice_ro2_5_1", "choice_ro2_5_2", "choice_ro2_5_3"],
        "scene_ro2_6_enter" => &["choice_ro2_6_1", "choice_ro2_6_10"],
        "scene_ro2_6_1" => &["choice_ro2_6_2", "choice_ro2_6_3", "choice_ro2_6_4", "choice_ro2_6_5"],
        "scene_ro2_6_2" => &["choice_ro2_6_6"],
        "scene_ro2_6_3" => &["choice_ro2_6_7"],
        "scene_ro2_6_4" => &["choice_ro2_6_8"],
        "scene_ro2_6_5" => &["choice_ro2_6_9"],
        "scene_ro2_blood1_enter" => &["choice_ro2_blood1_1", "choice_ro2_blood1_2"],
        "scene_ro2_liar1_enter" => &["choice_ro2_liar1_1", "choice_ro2_liar1_2"],
        "scene_ro2_liar2_enter" => &["choice_ro2_liar2_1", "choice_ro2_liar2_2", "choice_leave"],
        "scene_ro2_liar2_1" => &["choice_ro2_liar2_3"],
        "scene_ro2_liar2_2" => &["choice_ro2_liar2_4", "choice_ro2_liar2_5"],
        "scene_ro2_san1_enter" => &["choice_ro2_san1_1", "choice_ro2_san1_2", "choice_ro2_san1_3"],
        "scene_ro2_san1_2" => &["choice_ro2_san1_4"],
        "scene_ro2_1_1" | "scene_ro2_1_2" | "scene_ro2_1_3" |
        "scene_ro2_4_1" | "scene_ro2_4_2" | "scene_ro2_4_3" |
        "scene_ro2_5_1" | "scene_ro2_5_2" | "scene_ro2_5_3" |
        "scene_ro2_6_6" | "scene_ro2_6_7" |
        "scene_ro2_blood1_1" | "scene_ro2_blood1_2" |
        "scene_ro2_liar1_1" | "scene_ro2_liar1_2" |
        "scene_ro2_san1_1" | "scene_ro2_san1_3" => &["choice_leave"],
        "scene_ro2_sacrifice_enter" => &[EXCHANGE_CHOICE, "choice_ro2_sacrifice_2"],
        "scene_ro2_expedition_enter" => &[DISPATCH_CHOICE, "choice_ro2_expedition_2"],
        "scene_ro2_expedition_1"
        | "scene_ro2_expedition_2"
        | "scene_ro2_sacrifice_4"
        | "scene_ro2_sacrifice_5" => &["choice_leave"],
        _ => return None,
    };
    Some(choices.iter().map(|id| (*id).to_owned()).collect())
}

fn exchange_rarity(detail: &Record<'_>, id: &str) -> Option<i64> {
    let item = scrap::row(detail, "Items", id)?;
    if item.i64("Type") != Some(9) || !item.bool("CanSacrifice").unwrap_or(false) {
        return None;
    }
    if id.starts_with("rogue_2_relic_curse_") {
        return Some(2);
    }
    item.i64("Rarity").filter(|rarity| (2..=4).contains(rarity))
}

pub(in crate::rlv2) fn choice_available(detail: &Record<'_>, current: &Value, choice: &str) -> Option<bool> {
    match choice {
        "choice_ro2_liar2_1" => Some(super::super::blackstream_mechanics::has_relic(current, "rogue_2_relic_grace_60")),
        "choice_ro2_liar2_2" => Some(super::super::blackstream_mechanics::has_relic(current, "rogue_2_relic_grace_81")),
        EXCHANGE_CHOICE => Some(
            current["inventory"]["relic"]
                .as_object()
                .into_iter()
                .flat_map(|items| items.values())
                .filter_map(|item| item["id"].as_str())
                .any(|id| exchange_rarity(detail, id).is_some()),
        ),
        DISPATCH_CHOICE => Some(
            current["troop"]["expedition"]
                .as_array()
                .is_none_or(Vec::is_empty)
                && current["troop"]["chars"]
                    .as_object()
                    .is_some_and(|chars| !chars.is_empty()),
        ),
        _ => None,
    }
}

pub(in crate::rlv2) fn begin_exchange(
    state: &mut PlayerState,
    origin: &Value,
    player: &Value,
) -> Result<Value, RuleError> {
    let seq = next_event_index(state)?;
    let index = format!("e_{seq}");
    ext_set(
        state,
        EXCHANGE,
        json!({"index": index, "cursor": player["cursor"], "origin": origin}),
    )?;
    set_event_seq(state, seq + 1)?;
    Ok(json!({
        "index": index,
        "type": "SACRIFICE",
        "content": {"sacrifice": {"type": 0, "priceId": "", "cost": 0, "_choiceId": EXCHANGE_CHOICE}}
    }))
}

pub(in crate::rlv2) fn resolve_exchange(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    choice: Option<&str>,
    leave: bool,
) -> Result<Vec<Value>, RuleError> {
    let mut candidate = state.fork();
    let current = candidate
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的探索"))?;
    let mut player = current["player"].clone();
    let cursor = player["cursor"].clone();
    let pending = player["pending"]
        .as_array_mut()
        .filter(|rows| !rows.is_empty())
        .ok_or_else(|| RuleError::bad_request("当前没有待处理的收藏品交换"))?;
    let context = ext_get(&mut candidate, EXCHANGE)
        .filter(|context| {
            pending[0]["type"] == "SACRIFICE"
                && pending[0]["index"] == context["index"]
                && cursor == context["cursor"]
        })
        .ok_or_else(|| RuleError::bad_request("当前没有待处理的收藏品交换"))?;
    let next_scene = if leave || choice.is_none_or(str::is_empty) {
        context["origin"].clone()
    } else {
        let inst = choice.unwrap_or_default();
        let detail = pkg
            .record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .ok_or_else(|| RuleError::internal("水月主题配置缺失"))?;
        let offered = current["inventory"]["relic"][inst]["id"]
            .as_str()
            .unwrap_or_default();
        let rarity = exchange_rarity(&detail, offered)
            .ok_or_else(|| RuleError::bad_request("该收藏品不可交换"))?;
        let pool_config = active_pool_config(&mut candidate, THEME)?;
        let all = super::super::caerula_archive::pool(&mut candidate, &detail, &current, "relic");
        let pool: Vec<_> = all
            .into_iter()
            .filter(|id| {
                !blackstream_mechanics::has_relic(&current, id)
                    && !id.starts_with("rogue_2_relic_curse_")
                    && scrap::row(&detail, "Items", id).and_then(|row| row.i64("Rarity"))
                        == Some(rarity)
            })
            .collect();
        let rewards = pick_pool_n(
            seed(
                now,
                THEME,
                &format!("exchange|{}|{inst}", pending[0]["index"]),
            ),
            &pool,
            1,
            pool_config.as_ref(),
            PoolKind::ItemRelic,
        );
        let reward = rewards
            .first()
            .ok_or_else(|| RuleError::bad_request("该稀有度没有可用的交换藏品"))?;
        let (scene, option) = match rarity {
            2 => ("scene_ro2_sacrifice_1", "choice_ro2_sacrifice_3"),
            3 => ("scene_ro2_sacrifice_2", "choice_ro2_sacrifice_5"),
            _ => ("scene_ro2_sacrifice_3", "choice_ro2_sacrifice_7"),
        };
        candidate.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", inst])?;
        json!({
            "index": pending[0]["index"],
            "type": "SCENE",
            "content": {"scene": {
                "id": scene,
                "choices": {(option): 1},
                "choiceAdditional": {(option): {"rewards":[{"id":reward,"type":"ITEM","count":1}]}},
                "independent": false
            }}
        })
    };
    ext_remove(&mut candidate, EXCHANGE)?;
    pending[0] = next_scene;
    candidate.set_value(&["rlv2", "current", "player"], player)?;
    *state = candidate;
    Ok(Vec::new())
}

pub(in crate::rlv2) fn dispatch(
    state: &mut PlayerState,
    pkg: &Package,
    mut current: Value,
    choice: Option<&str>,
    leave: bool,
) -> Result<(), RuleError> {
    let mut candidate = state.fork();
    let mut player = current["player"].clone();
    let zone = player["cursor"]["zone"]
        .as_i64()
        .ok_or_else(|| RuleError::bad_request("缺少紧急运输所在的区域"))?;
    let pending = player["pending"]
        .as_array_mut()
        .filter(|rows| rows.len() >= 2)
        .ok_or_else(|| RuleError::bad_request("没有待处理的紧急运输"))?;
    if pending[0]["type"] != "EXPEDITION"
        || pending[0]["content"]["expedition"]["_choiceId"] != DISPATCH_CHOICE
        || pending[0]["content"]["expedition"]["_originEventIndex"] != pending[1]["index"]
        || pending[1]["content"]["scene"]["id"] != "scene_ro2_expedition_enter"
    {
        return Err(RuleError::bad_request("没有待处理的紧急运输"));
    }
    if let Some(id) = choice.filter(|id| !leave && !id.is_empty()) {
        if current["troop"]["chars"].get(id).is_none()
            || current["troop"]["expedition"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
        {
            return Err(RuleError::bad_request("该干员无法派遣或已有干员在外运输"));
        }
        let detail = pkg
            .record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .ok_or_else(|| RuleError::internal("水月主题配置缺失"))?;
        pending[1]["content"]["scene"] = choice::pinned_scene_content(
            &detail,
            &current,
            &current["player"],
            "scene_ro2_expedition_1",
        );
        ext_set_i64(&mut candidate, DISPATCH, zone)?;
        current["troop"]["expedition"] = json!([id]);
        current["troop"]["expeditionDetails"][id] = json!(0);
        candidate.set_value(&["rlv2", "current", "troop"], current["troop"].take())?;
        run_counter_add(&mut candidate, &["expeditions"], 1);
    }
    pending.remove(0);
    candidate.set_value(&["rlv2", "current", "player"], player)?;
    *state = candidate;
    Ok(())
}

fn mutation(id: &str) -> bool {
    id.strip_prefix("rogue_2_mutation_")
        .and_then(|suffix| suffix.parse::<u8>().ok())
        .is_some_and(|n| (1..=18).contains(&n))
}

pub(in crate::rlv2) fn prepare_return(state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &Value) -> bool {
    let Some(source) = ext_get_i64(state, DISPATCH) else {
        return false;
    };
    let Some(zone) = player["cursor"]["zone"].as_i64() else {
        return false;
    };
    if !(source < zone && zone <= 6 && player["cursor"]["position"].is_null())
        || current["troop"]["hasExpeditionReturn"] == true
    {
        return false;
    }
    let Some(id) = current
        .pointer("/troop/expedition/0")
        .and_then(Value::as_str)
    else {
        return false;
    };
    let operator = &current["troop"]["chars"][id];
    let is_upgrade = operator["upgradeLimited"] == true
        && recruit::upgrade_source(state, pkg, operator).is_some_and(|value| value["evolvePhase"] == 2);
    let is_cure = operator["charBuff"]
        .as_array()
        .is_some_and(|buffs| buffs.iter().filter_map(Value::as_str).any(mutation));
    current["troop"]["expeditionReturn"] = json!({
        "char": [{"instId": id, "isUpgrade": is_upgrade, "isCure": is_cure, "isCandle": false}],
        "rewards": [{"id": "rogue_2_population", "count": 2, "instId": id}]
    });
    current["troop"]["hasExpeditionReturn"] = json!(true);
    true
}

pub(in crate::rlv2) fn confirm_return(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> Result<(), RuleError> {
    let mut candidate = state.fork();
    let mut current = candidate
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的探索"))?;
    if current["troop"]["hasExpeditionReturn"] != true {
        return Ok(());
    }
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("水月主题配置缺失"))?;
    let returns = current["troop"]["expeditionReturn"].clone();
    let row = &returns["char"][0];
    let id = row["instId"]
        .as_str()
        .filter(|id| {
            current["troop"]["expedition"][0].as_str() == Some(*id)
                && current["troop"]["chars"].get(*id).is_some()
        })
        .ok_or_else(|| RuleError::internal("紧急运输归队记录缺少干员"))?;
    let mut player = current["player"].clone();
    let operator = &mut current["troop"]["chars"][id];
    if row["isUpgrade"] == true {
        if let Some(source) = recruit::upgrade_source(&mut candidate, pkg, operator)
            .filter(|ch| ch["evolvePhase"] == 2)
        {
            recruit::project_direct_upgrade(&source, operator);
            run_counter_add(&mut candidate, &["upgradeChar"], 1);
            run_counter_add(&mut candidate, &["caerulaUpgrades"], 1);
            // PRTS《水月与深蓝之树》地区委托：归队进阶计入探索统计，但不推进「传授经验」。
        }
    }
    if row["isCure"] == true {
        if let Some(buffs) = operator["charBuff"].as_array_mut() {
            buffs.retain(|buff| buff.as_str().is_none_or(|id| !mutation(id)));
        }
    }
    for reward in returns["rewards"].as_array().into_iter().flatten() {
        grant_reward_item(
            &mut candidate,
            pkg,
            THEME,
            &detail,
            &mut player,
            &mut current,
            reward,
            now,
        )?;
    }
    if let Some(details) = current["troop"]["expeditionDetails"].as_object_mut() {
        details.remove(id);
        candidate.remove_value_with_delta(&[
            "rlv2",
            "current",
            "troop",
            "expeditionDetails",
            id,
        ])?;
    }
    current["troop"]["expedition"] = json!([]);
    current["troop"]["expeditionReturn"] = Value::Null;
    current["troop"]["hasExpeditionReturn"] = json!(false);
    ext_remove(&mut candidate, DISPATCH)?;
    candidate.set_value(&["rlv2", "current", "player"], player)?;
    candidate.set_value(&["rlv2", "current", "troop"], current["troop"].take())?;
    *state = candidate;
    Ok(())
}

pub(in crate::rlv2) fn validate_squad(state: &mut PlayerState, squad: &Value) -> Result<(), RuleError> {
    if let Some(dispatched) = state.get(&["rlv2", "current", "troop", "expedition"]) {
        let selected = jiyuan_mechanics::squad_members(squad);
        if dispatched
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|id| selected.contains(id))
        {
            return Err(RuleError::bad_request("紧急调遣中的干员尚未归队"));
        }
    }
    Ok(())
}
