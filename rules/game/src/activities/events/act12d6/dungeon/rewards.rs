use super::choices::apply_choice;
use super::*;

pub(in super::super) fn gain(run: &mut Run<'_>, id: &str, count: i64) -> RuleResult<Value> {
    RuleError::internal_if(count <= 0, "灰蕈迷境奖励数量无效")?;
    let kind = text(&run.content["itemTable"]["items"][id]["type"]);
    match kind {
        "HP" => inc(&mut run.current["status"]["hp"], count),
        "GOLD" => inc(&mut run.current["status"]["gold"], count),
        "POPULATION" => inc(&mut run.current["status"]["populationMax"], count),
        "SQUAD_CAPACITY" => {
            let max = number(&run.content["constTable"]["squadCapacityMax"]);
            let capacity = &mut run.current["status"]["squadCapacity"];
            *capacity = json!(number(capacity).saturating_add(count).min(max));
        }
        "RELIC" | "RECRUIT_TICKET" | "UPGRADE_TICKET" => {
            if kind == "RELIC" && owns(run, id) {
                return Ok(item(id, 0));
            }
            let index = loop {
                run.meta.next_item = run
                    .meta
                    .next_item
                    .checked_add(1).or_internal("灰蕈迷境物品编号耗尽")?;
                let id = run.meta.next_item.to_string();
                if run.current["inventory"].get(&id).is_none() {
                    break id;
                }
            };
            run.current["inventory"][&index] =
                json!({"index":index,"id":id,"count":count,"ts":run.now,"recruit":[],"upgrade":[]});
            if kind == "RELIC" {
                inc(&mut run.current["record"]["holdRelicCount"], 1);
                inc(&mut run.stable["relic"][id]["cnt"], 1);
                let content = run.content;
                for buff in content["itemTable"]["relics"][id]["buffs"].array_items()
                    .filter(|buff| buff["key"] == "immediate_reward")
                {
                    let reward_id = value_text(buff, "id");
                    let count = amount(blackboard(buff, "count"));
                    if count < 0 {
                        let field = match reward_id {
                            "hp" => "hp",
                            "gold" => "gold",
                            "population" => "populationMax",
                            "squad_capacity" => "squadCapacity",
                            _ => return Err(RuleError::internal("灰蕈迷境藏品扣除的资源无效")),
                        };
                        inc(&mut run.current["status"][field], count);
                    } else {
                        gain(run, reward_id, count)?;
                    }
                }
                if id == "relic_b4" {
                    run.current["status"]["hp"] = json!(1);
                }
            }
        }
        _ => return Err(RuleError::internal(format!("未知的灰蕈迷境物品 {id}"))),
    }
    inc(&mut run.meta.counters["gain_resource"][id], count);
    Ok(item(id, count))
}

pub(in super::super) fn blackboard<'a>(buff: &'a Value, key: &str) -> &'a Value {
    buff["blackboard"].array_items()
        .find(|row| row["key"] == key)
        .unwrap_or(&Value::Null)
}

pub(in super::super) fn amount(row: &Value) -> i64 {
    row["value"].as_f64().unwrap_or_default().round() as i64
}

pub(super) fn value_text<'a>(buff: &'a Value, key: &str) -> &'a str {
    text(&blackboard(buff, key)["valueStr"])
}

pub(super) fn factor(buff: &Value) -> f64 {
    blackboard(buff, "up")["value"].as_f64().unwrap_or_default()
}

pub(in super::super) fn relic_buffs<'r>(run: &'r Run<'_>) -> impl Iterator<Item = &'r Value> {
    let relics: &'r Value = &run.content["itemTable"]["relics"];
    run.current["inventory"].object_values()
        .filter(|item| number(&item["count"]) > 0)
        .filter_map(|item| item["id"].as_str())
        .flat_map(move |id| relics[id]["buffs"].array_items())
}

pub(in super::super) fn battle_earn(run: &Run<'_>, id: &str, count: i64) -> i64 {
    let increase: f64 = relic_buffs(run)
        .filter(|buff| {
            buff["key"] == "up_reward"
                && value_text(buff, "id") == id
                && value_text(buff, "mask")
                    .split(',')
                    .any(|mask| mask == "battle")
        })
        .map(factor)
        .sum();
    (count as f64 * (1.0 + increase)).round() as i64
}

pub(super) fn reward_item(run: &Run<'_>, id: String, source: &str) -> String {
    relic_buffs(run)
        .find(|effect| {
            effect["key"] == "change_reward"
                && value_text(effect, "from") == id
                && value_text(effect, "mask")
                    .split(',')
                    .any(|mask| mask == source)
        })
        .map_or(id, |effect| value_text(effect, "to").to_owned())
}

pub(super) fn on_enter(run: &mut Run<'_>, battle: bool) -> RuleResult {
    let mask = if battle { "BAT" } else { "NOBAT" };
    let rewards: Vec<_> = relic_buffs(run)
        .filter(|effect| {
            effect["key"] == "node_into_reward"
                && value_text(effect, "node").split(',').any(|value| value == mask)
        })
        .map(|effect| {
            (
                value_text(effect, "id").to_owned(),
                amount(blackboard(effect, "count")),
            )
        })
        .collect();
    for (id, count) in rewards {
        if count > 0 {
            gain(run, &id, count)?;
        } else if id == "hp" {
            let hp = &mut run.current["status"]["hp"];
            let lost = (-count).min(number(hp).saturating_sub(1).max(0));
            inc(hp, -lost);
            inc(&mut run.meta.counters["cost_hp"], lost);
        }
    }
    Ok(())
}

pub(super) fn recruit_tickets(run: &Run<'_>, profession_counts: &[usize]) -> Vec<String> {
    run.content["itemTable"]["recruitTickets"].object_entries()
        .filter(|(id, data)| {
            !id.ends_with("_sp")
                && data["professionList"]
                    .as_array()
                    .is_some_and(|v| profession_counts.contains(&v.len()))
        })
        .map(|(id, _)| id.clone())
        .collect()
}

pub(in super::super) fn pick_relic(run: &mut Run<'_>, rarity: Option<&str>) -> Option<String> {
    let pool = run.content["itemTable"]["items"].object_entries()
        .filter(|(id, data)| {
            data["type"] == "RELIC"
                && number(&data["value"]) > 0
                // 首开图鉴中事件、结局、行动奖励和难度专属藏品同样有估值。
                && !matches!(number(&data["sortId"]), 26 | 160..=170 | 177..=182)
                && rarity.is_none_or(|value| data["rarity"] == value)
                && available(run, id)
                && !owns(run, id)
        })
        .map(|(id, _)| id.clone())
        .collect();
    run.choose(pool, 1).pop()
}

pub(in super::super) fn initial_reward(
    run: &mut Run<'_>,
    phase: &str,
    branch: &str,
    select: &str,
) -> RuleResult<Items> {
    run.require(phase)?;
    let option = run.current["initialRewards"][branch]["items"]
        .as_array()
        .and_then(|items| {
            items.iter().position(|item| item["id"] == select && number(&item["count"]) > 0)
        }).or_bad_request("开局选项不存在")?;
    let gained = gain(run, select, 1)?;
    if phase == FIRST_RELIC {
        run.current["record"]["initialRelic"] = json!(select);
    } else {
        run.meta.counters["initial_ticket"][run.meta.next_item.to_string()] = json!(true);
        let items = &mut run.current["initialRewards"][branch]["items"];
        inc(&mut items[option]["count"], -1);
        if items
            .as_array()
            .is_some_and(|items| items.iter().any(|item| number(&item["count"]) > 0))
        {
            return Ok(Items::new(vec![gained]));
        }
    }
    run.current["initialRewards"][branch]["done"] = json!(true);
    let next = if phase == FIRST_RECRUIT {
        MOVE
    } else if run.current["initialRewards"]["scene"]["scene"].is_string() {
        FIRST_SCENE
    } else {
        FIRST_RECRUIT
    };
    run.set_phase(next);
    Ok(Items::new(vec![gained]))
}

pub(in super::super) fn initial_scene(run: &mut Run<'_>, choice: &str) -> RuleResult<Items> {
    run.require(FIRST_SCENE)?;
    RuleError::reject_if(run.current["initialRewards"]["scene"]["choices"][choice] != true, "开局行动奖励不存在")?;
    let items = apply_choice(run, choice)?;
    run.current["initialRewards"]["scene"]["done"] = json!(true);
    run.set_phase(FIRST_RECRUIT);
    Ok(Items::new(items))
}

fn battle_ticket(run: &mut Run<'_>, index: &str) -> Option<Value> {
    let ticket = run.choose(recruit_tickets(run, &[1]), 1).pop()?;
    let id = reward_item(run, ticket, "battle");
    Some(reward(index, vec![item(&id, 1)]))
}

pub(in super::super) fn battle_rewards(run: &mut Run<'_>, kind: &str, bonus: bool) -> Vec<Value> {
    let gold = 3
        + zone(run)
        + if kind == BOSS {
            3
        } else {
            i64::from(kind == ELITE)
        };
    let mut rewards = vec![reward(
        "1",
        vec![item("gold", battle_earn(run, "gold", gold))],
    )];
    rewards.extend(battle_ticket(run, "2"));
    let extra = relic_buffs(run)
        .filter(|buff| buff["key"] == "battle_extra_recruit")
        .map(factor)
        .fold(0.0, f64::max);
    if extra > 0.0 && run.sample(100) < (extra * 100.0).round() as usize {
        rewards.extend(battle_ticket(run, "4"));
    }
    if kind == BOSS || kind == ELITE || bonus || run.sample(3) == 0 {
        let mut options: Vec<_> = pick_relic(run, None)
            .map(|id| item(&id, 1))
            .into_iter()
            .collect();
        if kind == BOSS && zone(run) == 2 && owns(run, "relic_169") {
            options.push(item("relic_170", 1));
        }
        if !options.is_empty() {
            rewards.push(reward("3", options));
        }
    }
    rewards
}

pub(in super::super) fn select_reward(run: &mut Run<'_>, select: &Value) -> RuleResult<Items> {
    run.require(REWARD)?;
    let selected = select
        .as_array().filter(|rows| !rows.is_empty()).or_bad_request("请选择有效的战斗奖励")?;
    let pos = position(run)?;
    let rewards = node_mut(run, pos)["battleReward"]
        .as_array_mut().or_internal("灰蕈迷境节点缺少战斗奖励列表")?;
    let mut choices = Vec::with_capacity(selected.len());
    for row in selected {
        let index = text(&row["index"]);
        let sub = text(&row["sub"]);
        let group = rewards
            .iter_mut()
            .find(|group| group["index"] == index && group["done"] == false)
            .or_bad_request("战斗奖励不存在或已领取")?;
        let item = group["items"]
            .get(sub)
            .or_else(|| {
                group["items"]
                    .as_object()
                    .filter(|items| items.len() == 1 && sub.is_empty())
                    .and_then(|items| items.values().next())
            }).or_bad_request("战斗奖励选项不存在")?;
        choices.push((text(&item["id"]).to_owned(), number(&item["count"])));
        group["done"] = json!(true);
    }
    let items = choices
        .into_iter()
        .map(|(id, count)| gain(run, &id, count))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Items::new(items))
}
