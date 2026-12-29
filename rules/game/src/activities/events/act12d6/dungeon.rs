mod choices;
mod map;
mod rewards;

pub(super) use choices::select_choice;
use map::{generate_floor, key};
pub(super) use map::{finish_node, move_to, node, node_mut, position, zone};
use rewards::{factor, recruit_tickets, reward_item, value_text};
pub(super) use rewards::{
    amount, battle_earn, battle_rewards, blackboard, gain, initial_reward, initial_scene,
    pick_relic, relic_buffs, select_reward,
};

use super::*;

pub(super) const NORMAL: &str = "BATTLE_NORMAL";
pub(super) const ELITE: &str = "BATTLE_ELITE";
pub(super) const BOSS: &str = "BATTLE_BOSS";
const REST: &str = "REST";
const INCIDENT: &str = "INCIDENT";
const TREASURE: &str = "TREASURE";
const ENTERTAINMENT: &str = "ENTERTAINMENT";

pub(super) fn create(run: &mut Run<'_>, mode: &str, uuid: &str, last_passed_zone: i64) -> RuleResult {
    let mode_data = &run.content["modes"][mode];
    RuleError::reject_if(!mode_data.is_object(), "未知的灰蕈迷境难度")?;
    let prerequisite = mode_data["unlockMode"].as_str().or_internal("灰蕈迷境难度缺少解锁条件")?;
    if !prerequisite.is_empty() && number(&run.stable["mode"][mode]["uts"]) <= 0 {
        return Err(RuleError::bad_request("该探索难度尚未解锁"));
    }
    let full_unlock = run.meta.full_unlock;
    run.meta = RunMeta {
        rng: uuid
            .bytes()
            .fold(0_u64, |seed, byte| seed.rotate_left(5) ^ u64::from(byte)),
        full_unlock,
        counters: json!({}),
        ..RunMeta::default()
    };
    let buffs = &run.stable["outBuff"];
    run.current = empty_current();
    run.current["status"] = json!({
        "uuid": uuid, "level": 1, "exp": 0,
        "hp": 6 + number(&buffs["outbuff_hp"]).clamp(0, 2),
        "gold": 5 + number(&buffs["outbuff_gold"]).clamp(0, 5),
        "squadCapacity": 6, "populationCost": 0, "populationMax": 6,
        "cursor":{"zoneIndex":0,"position":{"x":0,"y":0},"state":FIRST_RELIC},
        "perfectWinStreak": 0, "mode": mode, "ending":"ro_ending_1",
        "showBattleCharInstId": -1, "startTime": run.now, "endTime": -1
    });
    run.current["record"] = json!({"unlockRelic":[],"unlockMode":[],"initialRelic":"","ending":""});
    let teams = (1..=8)
        .map(|i| format!("relic_b{i}"))
        .filter(|id| available(run, id))
        .map(|id| item(&id, 1))
        .collect();
    run.current["initialRewards"]["relic"] = initial_reward_options("initial_relic", teams);
    let tickets = recruit_tickets(run, &[1]);
    let mut initial: Vec<_> = run
        .choose(tickets, 3)
        .into_iter()
        .map(|id| item(&id, 1))
        .collect();
    if let Some(ticket) = initial.last_mut() {
        let id = format!("{}_sp", text(&ticket["id"]));
        *ticket = item(&id, 1);
    }
    run.current["initialRewards"]["recruit"] = initial_reward_options("initial_recruit", initial);
    if last_passed_zone >= 2 {
        let choices = run.choose(
            (1..=6).map(|i| format!("choice_startbuff_{i}")).collect(),
            3,
        );
        run.current["initialRewards"]["scene"] = scene("scene_startbuff_enter", choices);
    }
    if mode == "easy" {
        gain(run, "relic_178", 1)?;
    } else if mode == "difficult" {
        let curse = format!("relic_{}", 179 + run.sample(4));
        gain(run, &curse, 1)?;
        if let Some(id) = pick_relic(run, Some("NORMAL")) {
            gain(run, &id, 1)?;
        }
    }
    generate_floor(run, 0)
}

fn text(value: &Value) -> &str {
    value.str_or_empty()
}

pub(super) fn item(id: &str, count: i64) -> Value {
    json!({"id":id,"count":count})
}

fn initial_reward_options(index: &str, items: Vec<Value>) -> Value {
    json!({"index":index,"items":items,"done":false})
}

fn reward(index: &str, choices: Vec<Value>) -> Value {
    let choices = choices
        .into_iter()
        .map(|entry| (text(&entry["id"]).to_owned(), entry))
        .collect::<serde_json::Map<_, _>>();
    json!({"index":index,"items":choices,"done":false})
}

fn scene(id: &str, choices: Vec<String>) -> Value {
    let choices = choices
        .into_iter()
        .map(|choice| (choice, json!(true)))
        .collect::<serde_json::Map<_, _>>();
    json!({"scene":id,"choices":choices,"done":false})
}

pub(super) fn owns(run: &Run<'_>, id: &str) -> bool {
    run.current["inventory"].as_object().is_some_and(|items| {
        items
            .values()
            .any(|v| v["id"] == id && number(&v["count"]) > 0)
    })
}

pub(super) fn available(run: &Run<'_>, id: &str) -> bool {
    run.meta.full_unlock
        || run.content["itemTable"]["items"][id]["unlockCond"].is_null()
        || number(&run.stable["relic"][id]["uts"]) > 0
}

fn shop(run: &mut Run<'_>) -> Vec<Value> {
    let mut items: Vec<_> = (0..4).filter_map(|_| pick_relic(run, None)).collect();
    items.sort_unstable();
    items.dedup();
    let tickets = recruit_tickets(run, &[1, 2, 4]);
    items.extend(run.choose(tickets, 3));
    let factor = 1.0
        + relic_buffs(run)
            .filter(|buff| buff["key"] == "shop_discount" && value_text(buff, "id") == "gold")
            .map(factor)
            .sum::<f64>();
    items.into_iter().enumerate().map(|(i, id)| {
        let base = number(&run.content["itemTable"]["items"][&id]["value"]);
        let price = (base as f64 * factor.max(0.0)).ceil() as i64;
        let id = reward_item(run, id, "shop");
        json!({"index":(i + 1).to_string(),"itemId":id,"count":1,"priceId":"gold","priceCount":price})
    }).collect()
}

pub(super) fn buy(run: &mut Run<'_>, select: &[String]) -> RuleResult<Items> {
    run.require(SHOP)?;
    RuleError::reject_if(select.is_empty(), "请选择有效的商品")?;
    let pos = position(run)?;
    let goods = node_mut(run, pos)["shop"]["goods"].as_array_mut().or_internal("灰蕈迷境商店缺少商品列表")?;
    let mut selected = Vec::with_capacity(select.len());
    let mut cost = 0_i64;
    for index in select {
        let slot = goods
            .iter().position(|v| v["index"] == index.as_str()).or_bad_request("商品不存在或已购完")?;
        let entry = goods.remove(slot);
        cost = cost.saturating_add(number(&entry["priceCount"]));
        selected.push(entry);
    }
    RuleError::reject_if(cost > number(&run.current["status"]["gold"]), "源石锭不足")?;
    inc(&mut run.current["status"]["gold"], -cost);
    inc(&mut run.meta.counters["shop_cost_gold"], cost);
    let mut gained = Vec::new();
    for entry in selected {
        gained.push(gain(run, text(&entry["itemId"]), number(&entry["count"]))?);
    }
    Ok(Items::new(gained))
}
