use crate::rlv2::{event, random, resource};
use dtnext_data::record::key_values;
use dtnext_rules_core::{character, ext, prelude::*};

const PATH: &[&str] = &["rlv2", "current", "player", "nodeMission"];

#[derive(Debug, Clone, Copy)]
pub enum NodeMissionAction {
    Confirm,
    GiveUp,
    CloseTip,
}

pub(super) fn offer(s: &mut PlayerState, p: &Package, rarity: i64) -> RuleResult<String> {
    let d = resource::detail(s, p)?;
    let options: Vec<_> = key_values(d.list("TaskData"))
        .filter(|(_, t)| t.i64_or_zero("TaskRarity") == rarity)
        .map(|(id, _)| id)
        .collect();
    Ok(options[random::below(s, "commission", &rarity.to_string(), options.len())?].to_owned())
}

fn number(id: &str) -> RuleResult<usize> {
    id.strip_prefix("rogue_2_task_")
        .and_then(|x| x.parse().ok())
        .or_internal("水月委托编号错误")
}

pub(super) fn accept(s: &mut PlayerState, p: &Package, task: &str) -> RuleResult {
    resource::detail(s, p)?
        .dict_record("TaskData", task)
        .or_internal("缺少委托定义")?;
    let n = number(task)?;
    let target = [
        0, 4, 4, 15, 3, 6, 2, 2, 2, 2, 50, 3, 1, 20, 10, 1, 2, 2, 1, 1,
    ]
    .get(n)
    .copied()
    .or_internal("未知委托条件")?;
    s.set_value(
        PATH,
        json!({"id":task,"state":0,"progress":[0,target],"tip":false}),
    )?;
    Ok(())
}

fn advance(s: &mut PlayerState, value: impl FnOnce(usize) -> i64) -> RuleResult {
    let Some(mut row) = s.get(PATH).filter(|v| v["state"] == 0) else {
        return Ok(());
    };
    let id = row["id"].str_or_empty().to_owned();
    let amount = value(number(&id)?);
    if amount <= 0 {
        return Ok(());
    }
    let target = row["progress"][1].i64_or_zero();
    let current = (row["progress"][0].i64_or_zero() + amount).min(target);
    row["progress"][0] = json!(current);
    if current == target {
        row["state"] = json!(1);
        let path = &["rlv2", "run", "nodeMissions"];
        let count = ext::ext_get_i64(s, path).unwrap_or_default();
        ext::ext_set_i64(s, path, count + 1)?;
        ext::ext_set_i64(s, &["rlv2", "run", "record", "nodeMission", &id], 1)?;
    }
    s.set_value(PATH, row)?;
    Ok(())
}

pub(crate) fn spent(s: &mut PlayerState, id: &str, count: i64) -> RuleResult {
    advance(s, |n| match (n, id) {
        (4, "rogue_2_key") | (5, "rogue_2_dice") | (14, "rogue_2_gold") => count,
        _ => 0,
    })
}
pub(crate) fn san(s: &mut PlayerState, gain: i64) -> RuleResult {
    advance(s, |n| if n == 3 { gain } else { 0 })
}
pub(crate) fn recruit(s: &mut PlayerState, upgrade: bool) -> RuleResult {
    advance(s, |n| {
        i64::from(matches!((n, upgrade), (11, true) | (17, false)))
    })
}
pub(crate) fn roll(s: &mut PlayerState, face: i64) -> RuleResult {
    advance(s, |n| i64::from(n == 19 || n == 12 && face >= 6))
}
pub(crate) fn arrived(s: &mut PlayerState, kind: i64) -> RuleResult {
    advance(s, |n| {
        i64::from(matches!((n, kind), (15, 1) | (16, 32) | (18, 16)))
    })
}

pub(crate) fn buffs(s: &mut PlayerState, buffs: &mut Vec<Value>) {
    let Some(row) = s.get(PATH).filter(|v| v["state"] == 0) else {
        return;
    };
    match row["id"].str_or_empty(){
        "rogue_2_task_001"=>buffs.push(json!({"key":"level_char_limit_add","blackboard":[{"key":"value","value":-2}]})),
        "rogue_2_task_002"=>buffs.push(json!({"key":"enemy_attribute_mul","blackboard":[{"key":"max_hp","value":0.3},{"key":"atk","value":0.3}]})),
        _=>{}
    }
}

pub(crate) fn battle(
    s: &mut PlayerState,
    p: &Package,
    roster: &Value,
    won: bool,
    kills: i64,
    sea: i64,
) -> RuleResult {
    advance(s, |n| match n {
        1 | 2 => i64::from(won),
        6..=9 if won => {
            let excluded = [
                ["TANK", "WARRIOR"],
                ["CASTER", "SNIPER"],
                ["MEDIC", "SUPPORT"],
                ["PIONEER", "SPECIAL"],
            ][n - 6];
            i64::from(
                !roster
                    .array_items()
                    .filter_map(|v| v.field_str("currentTmpl").or_else(|| v.field_str("charId")))
                    .filter_map(|id| character::char_profession(p, id))
                    .any(|job| excluded.contains(&job.as_str())),
            )
        }
        10 => kills,
        13 => sea,
        _ => 0,
    })
}

fn publish(s: &mut PlayerState, p: &Package, scene: &str) -> RuleResult {
    let d = resource::detail(s, p)?;
    d.dict_record("ChoiceScenes", scene)
        .or_internal("委托奖励场景缺失")?;
    let (prefix, step) = scene.rsplit_once('_').or_internal("委托场景没有阶段")?;
    let prefix = prefix.replacen("scene_", "choice_", 1);
    let high = prefix.ends_with('3');
    let mut slots = match step {
        "enter" => vec![1, 2, 3, 4, 5],
        "1" => vec![if high { 12 } else { 13 }],
        "2" => (8..=if high { 11 } else { 12 }).collect(),
        "3" => vec![],
        _ => return Err(RuleError::internal("委托场景阶段未知")),
    };
    let mut choices = json!({});
    let mut extra = json!({});
    while !slots.is_empty() && choices.object_entries().count() < 3 {
        let index = random::below(s, "taskReward", scene, slots.len())?;
        let choice = format!("{prefix}_{}", slots.remove(index));
        d.dict_record("Choices", &choice)
            .or_internal("委托奖励选项缺失")?;
        choices[&choice] = json!(1);
        extra[&choice] = json!({"rewards":[]});
    }
    if matches!(step, "1" | "3") {
        choices["choice_leave"] = json!(1);
        extra["choice_leave"] = json!({"rewards":[]});
    }
    event::insert(
        s,
        None,
        event::Kind::Scene,
        json!({"scene":{"id":scene,"choices":choices,"choiceAdditional":extra,"independent":true}}),
    )?;
    Ok(())
}

pub fn node_mission(
    s: &mut PlayerState,
    p: &Package,
    _now: i64,
    action: NodeMissionAction,
) -> RuleResult {
    let Some(mut task) = s.get(PATH).filter(Value::is_object) else {
        return Ok(());
    };
    match action {
        NodeMissionAction::CloseTip => task["tip"] = json!(true),
        NodeMissionAction::GiveUp => {
            s.remove_value_with_delta(PATH)?;
            return Ok(());
        }
        NodeMissionAction::Confirm => {
            if task["state"] == 2 {
                return Ok(());
            }
            RuleError::reject_if(task["state"] != 1, "委托尚未完成")?;
            let reward = resource::detail(s, p)?
                .dict_record("TaskData", task["id"].str_or_empty())
                .and_then(|row| row.nonempty_str("RewardSceneId"))
                .or_internal("委托没有对应奖励场景")?;
            task["state"] = json!(2);
            publish(s, p, reward)?;
        }
    }
    s.set_value(PATH, task)?;
    Ok(())
}

pub(super) fn reward(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    choice: &str,
    pushes: &mut Vec<Value>,
) -> RuleResult {
    let definition = resource::detail(s, p)?
        .dict_record("Choices", choice)
        .or_bad_request("未知的委托奖励")?;
    let scene = definition
        .nonempty_str("NextSceneId")
        .or_internal("委托没有后续场景")?;
    let (tier, key) = choice
        .strip_prefix("choice_ro2_taskreward")
        .and_then(|v| v.split_once('_'))
        .or_internal("委托奖励编号错误")?;
    let slot = key
        .parse::<usize>()
        .map_err(|_| RuleError::internal("委托奖励项无效"))?;
    if !scene.ends_with("_2") {
        let mut grant =
            |id: &str, count: i64| resource::grant(s, p, now, id, count, "mission", pushes);
        match (tier, slot) {
            ("1" | "2", 1 | 8) => grant("pool_small_gift", 1)?,
            ("3", 1 | 8) => grant("pool_treasure", 1)?,
            ("3", 3 | 9) => {
                grant("rogue_2_population", 3)?;
                grant("rogue_2_recruit_ticket_all", 1)?;
            }
            ("3", 5 | 11) => {
                grant("rogue_2_gold", 8)?;
                grant("rogue_2_key", 2)?;
            }
            ("2", 2 | 9) => {
                let n = random::below(s, "taskTicket", choice, 4)? + 1;
                resource::grant(
                    s,
                    p,
                    now,
                    &format!("rogue_2_recruit_ticket_double_{n}"),
                    1,
                    "mission",
                    pushes,
                )?;
            }
            _ => {
                let item = definition
                    .table("DisplayData")
                    .and_then(|r| r.nonempty_str("ItemId"))
                    .or_internal("委托奖励没有物品")?;
                let count = match (tier, slot) {
                    ("1", 2 | 9) => 2,
                    ("1", 3 | 10) => 3,
                    ("1", 4 | 11) => 5,
                    ("2", 3 | 10) => 4,
                    ("2", 4 | 11) => 7,
                    ("2", 5 | 12) => 3,
                    ("3", 4 | 10) => 12,
                    _ => 1,
                };
                grant(item, count)?;
            }
        }
    }
    publish(s, p, scene)
}
