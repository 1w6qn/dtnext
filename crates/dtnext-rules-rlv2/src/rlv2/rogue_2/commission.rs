use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use super::super::*;
use super::super::runtime::pending::PendingQueue;

pub(in crate::rlv2) const NODE: i64 = 16_384;
pub(in crate::rlv2) const SCENE: &str = "scene_ro2_task_enter";
const THEME: &str = "rogue_2";
const STATUS: &[&str] = &["rlv2", "current", "player", "nodeMission"];

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NodeMissionAction {
    Confirm,
    GiveUp,
    CloseTip,
}

fn tasks<'a>(detail: &Record<'a>) -> impl Iterator<Item = Record<'a>> + use<'a> {
    detail.records("TaskData").filter_map(|row| row.table("Value"))
}

fn task_number(id: &str) -> Option<u8> {
    id.strip_prefix("rogue_2_task_")?.parse().ok()
}

fn active(player: &Value) -> Option<u8> {
    let task = &player["nodeMission"];
    (task["state"].as_i64() == Some(0))
        .then(|| task_number(task["id"].as_str()?))
        .flatten()
}

#[derive(Clone, Copy)]
enum BattleModifier {
    DeployLimit(i64),
    EnemyScale(f64),
}

struct Objective {
    target: i64,
    minimum_roll: Option<i64>,
    battle_modifier: Option<BattleModifier>,
}

fn positive(text: &str) -> Option<i64> {
    text.parse::<i64>().ok().filter(|&value| value > 0)
}

fn count_text(text: &str) -> Option<i64> {
    positive(text).or_else(|| "一二三四五六七八九十".chars()
        .position(|digit| text.starts_with(digit) && text.len() == digit.len_utf8())
        .map(|index| (index + 1) as i64))
}

fn objective(number: u8, description: &str) -> Option<Objective> {
    let amount = |prefix: &str, suffix: &str| {
        positive(description.strip_prefix(prefix)?.strip_suffix(suffix)?)
    };
    let mut minimum_roll = None;
    let mut battle_modifier = None;
    let target = match number {
        1 | 2 => {
            let (target, clause) = description.strip_prefix("通过接下来")?.split_once("场战斗，并且")?;
            battle_modifier = Some(if number == 1 {
                let delta = clause.strip_prefix("可同时部署人数<@ro2.lose>")?.strip_suffix("</>")?
                    .parse::<i64>().ok().filter(|&delta| delta < 0)?;
                BattleModifier::DeployLimit(delta)
            } else {
                let percent = clause.strip_prefix("敌人的生命值，攻击力<@ro2.lose>+")?
                    .strip_suffix("%</>")?.parse::<u32>().ok().filter(|&value| value > 0)?;
                BattleModifier::EnemyScale(f64::from(percent) / 100.0)
            });
            count_text(target)?
        }
        3 => amount("累计获得<@ro2.get>", "</>灯火")?,
        4 => amount("累计消耗<@ro2.lose>", "</>钥匙")?,
        5 => amount("累计消耗<@ro2.lose>", "</>掷骰次数")?,
        6..=9 => {
            let excluded = match number {
                6 => "重装和近卫",
                7 => "术师和狙击",
                8 => "医疗和辅助",
                _ => "先锋和特种",
            };
            amount(&format!("不编入{excluded}干员累计通过<@ro2.lose>"), "</>场战斗")?
        }
        10 => amount("累计击败<@ro2.lose>", "</>个敌人")?,
        11 => amount("累计进阶<@ro2.get>", "</>名干员（不包括通过紧急调遣进阶的干员）")?,
        12 => {
            minimum_roll = Some(amount("使用骰子，并掷出一次大于等于<@ro2.get>", "</>的点数")?);
            1
        }
        13 => amount("累计击败<@ro2.lose>", "</>个海怪敌人")?,
        14 => amount("累计消耗<@ro2.lose>", "</>源石锭")?,
        15 => amount("进入<@ro2.get>", "</>次作战节点")?,
        16 => amount("累计进入<@ro2.get>", "</>次不期而遇节点")?,
        17 => amount("累计招募<@ro2.get>", "</>名新干员")?,
        18 => amount("进入<@ro2.get>", "</>次安全屋节点")?,
        19 => {
            minimum_roll = Some(1);
            count_text(description.strip_prefix("使用")?.strip_suffix("次骰子")?)?
        }
        _ => return None,
    };
    Some(Objective { target, minimum_roll, battle_modifier })
}

fn native_objective(detail: &Record<'_>, id: &str) -> Option<Objective> {
    let row = detail.dict_record("TaskData", id)?;
    if row.str("TaskId") != Some(id) { return None; }
    objective(task_number(id)?, row.str("TaskDesc")?)
}

pub(in crate::rlv2) fn offer(detail: &Record<'_>, player: &Value, roll: u64) -> Value {
    let mut choices = Map::new();
    let mut additional = Map::new();
    let mut rng = SeededRng::new(roll);
    let busy = matches!(player["nodeMission"]["state"].as_i64(), Some(0 | 1));
    for (choice, rarity) in [(1, 2), (2, 1), (3, 0)] {
        let mut eligible = tasks(detail)
            .filter(|row| row.enum_value("TaskRarity") == Some(rarity))
            .filter_map(|row| {
                let id = row.str("TaskId")?;
                objective(task_number(id)?, row.str("TaskDesc")?)?;
                Some(id)
            })
            .collect::<Vec<_>>();
        eligible.sort_unstable();
        let key = format!("choice_ro2_task_{choice}");
        if let Some(id) = eligible.get(rng_below(&mut rng, eligible.len())) {
            choices.insert(key.clone(), json!(i64::from(!busy)));
            additional.insert(
                key,
                json!({"rewards":[{"id":id,"type":"MISSION","count":1}]}),
            );
        }
    }
    choices.insert("choice_ro2_task_4".into(), json!(1));
    additional.insert("choice_ro2_task_4".into(), json!({"rewards":[]}));
    json!({"id":SCENE,"choices":choices,"choiceAdditional":additional})
}

pub(in crate::rlv2) fn accept(
    detail: &Record<'_>, player: &mut Value, scene: &Value, choice: &str,
) -> RuleResult {
    if scene["id"].as_str() != Some(SCENE) || choice == "choice_ro2_task_4" {
        return Ok(());
    }
    RuleError::reject_if(matches!(player["nodeMission"]["state"].as_i64(), Some(0 | 1)), "已有待完成的地区委托")?;
    let id = scene["choiceAdditional"][choice]["rewards"][0]["id"]
        .as_str().or_internal("地区委托选项缺少任务")?;
    let number = task_number(id).or_internal("无效地区委托")?;
    let task = native_objective(detail, id).or_bad_request("原包地区委托目标无法确认")?;
    player["nodeMission"] = json!({"id":id,"state":0,"progress":[0,task.target],
        "buff":if number == 1 { 6 } else { 0 },"tip":false});
    Ok(())
}

fn advance(player: &mut Value, amount: i64) {
    if amount <= 0 {
        return;
    }
    let task = &mut player["nodeMission"];
    let target = task["progress"][1].as_i64().unwrap_or(1);
    let count = task["progress"][0].i64_or_zero()
        .saturating_add(amount)
        .min(target);
    task["progress"][0] = json!(count);
    if count == target {
        task["state"] = json!(1);
    }
}

pub(in crate::rlv2) fn enter(player: &mut Value, node: i64, key_used: bool) {
    let amount = match active(player) {
        Some(4) => i64::from(key_used),
        Some(15) => i64::from(node == 1),
        Some(16) => i64::from(node == 32),
        Some(18) => i64::from(node == EV_REST),
        _ => 0,
    };
    advance(player, amount);
}

pub(in crate::rlv2) fn resource(player: &Value, current: &Value) -> Option<i64> {
    let (root, path, sign) = match active(player)? {
        3 => (current, "/module/san/sanity", 1),
        4 => (current, "/inventory/consumable/rogue_2_key", -1),
        5 => (current, "/module/dice/count", -1),
        _ => return None,
    };
    Some(sign * root.pointer(path).and_then(Value::as_i64).unwrap_or(0))
}

pub(in crate::rlv2) fn resources(player: &mut Value, current: &Value, before: Option<i64>) {
    if let Some((before, after)) = before.zip(resource(player, current)) {
        advance(player, after.saturating_sub(before));
    }
}

pub(in crate::rlv2) fn gold_spent(player: &mut Value, amount: i64) {
    if active(player) == Some(14) {
        advance(player, amount);
    }
}

pub(in crate::rlv2) fn rolled(pkg: &Package, player: &mut Value, roll: i64) {
    if !matches!(active(player), Some(12 | 19)) {
        return;
    }
    let minimum = pkg.rogue_detail(THEME).and_then(|detail| {
        native_objective(&detail, player["nodeMission"]["id"].as_str()?)?.minimum_roll
    });
    if minimum.is_some_and(|point| roll >= point) {
        advance(player, 1);
    }
}

pub(in crate::rlv2) fn recruited(player: &mut Value, upgraded: bool) {
    if matches!(
        (active(player), upgraded),
        (Some(11), true) | (Some(17), false)
    ) {
        advance(player, 1);
    }
}

pub(in crate::rlv2) fn runes(pkg: &Package, player: &Value, runes: &mut Vec<Value>) -> RuleResult {
    if !matches!(active(player), Some(1 | 2)) {
        return Ok(());
    }
    let modifier = pkg.rogue_detail(THEME).and_then(|detail| {
        native_objective(&detail, player["nodeMission"]["id"].as_str()?)?.battle_modifier
    }).or_bad_request("原包地区委托战斗效果无法确认")?;
    let rune = match modifier {
        BattleModifier::DeployLimit(delta) =>
            json!({"key":"level_char_limit_add","blackboard":[{"key":"value","value":delta}]}),
        BattleModifier::EnemyScale(factor) =>
            json!({"key":"enemy_attribute_mul","blackboard":[{"key":"max_hp","value":factor},{"key":"atk","value":factor}]}),
    };
    runes.push(rune);
    Ok(())
}

fn lineup_condition(pkg: &Package, current: &Value, player: &Value, squad: &Value) -> bool {
    let excluded = match active(player) {
        Some(6) => ["TANK", "WARRIOR"],
        Some(7) => ["CASTER", "SNIPER"],
        Some(8) => ["MEDIC", "SUPPORT"],
        Some(9) => ["PIONEER", "SPECIAL"],
        _ => return true,
    };
    !super::super::rogue_5_mechanics::squad_members(squad).iter().any(|id| {
        let member = &current["troop"]["chars"][id];
        common::member_profession(pkg, member)
            .as_deref()
            .is_some_and(|profession| excluded.contains(&profession))
    })
}

pub(in crate::rlv2) fn record_lineup(
    state: &mut PlayerState,
    pkg: &Package,
    squad: &Value,
) -> RuleResult {
    if let Some(current) = state
        .get(&["rlv2", "current"])
        .filter(|current| current["game"]["theme"].as_str() == Some(THEME))
    {
        if matches!(active(&current["player"]), Some(6..=9)) {
            let valid = lineup_condition(pkg, &current, &current["player"], squad);
            crate::ext::ext_set(state, &["rlv2", "battle", "commissionLineup"], json!(valid))?;
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn battle(
    pkg: &Package,
    player: &mut Value,
    snapshot: &Value,
    outcome: &BattleOutcome,
    won: bool,
) {
    if outcome.interrupt || outcome.give_up {
        return;
    }
    let amount = match active(player) {
        Some(1 | 2) => i64::from(won),
        Some(6..=9) => i64::from(won && snapshot["commissionLineup"].as_bool() == Some(true)),
        Some(10) => outcome.kill_cnt,
        Some(13) => outcome
            .enemy_kills
            .iter()
            .filter(|(id, _)| {
                super::super::common::native_enemy_races(pkg, id)
                    .is_some_and(|tags| tags.contains("seamonster"))
            })
            .map(|(_, count)| *count)
            .sum(),
        _ => 0,
    };
    advance(player, amount);
}

pub(in crate::rlv2) fn battle_dice(
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    event: &Value,
    outcome: &BattleOutcome,
) -> i64 {
    if outcome.interrupt || outcome.give_up {
        return 0;
    }
    let rolls = some_or!(event["content"]["battle"]["diceRoll"].as_array(), return 0);
    let card = some_or!(rogue_2_difficulty::battle_dice_card(pkg, current), return 0);
    // 一次部署和对应的自动技能属于同一次掷骰。只认本场配发的卡和实际使用的预投前缀。
    let deployed = outcome.deployments.get(&card).copied().unwrap_or_default();
    let triggered = pkg
        .record(CHARACTER_TABLE, CHARS_CONTAINER, &card)
        .and_then(|row| row.list("Skills"))
        .and_then(|skills| skills.table(0))
        .and_then(|skill| skill.str("SkillId"))
        .and_then(|id| outcome.skill_triggers.get(id))
        .copied()
        .unwrap_or_default();
    let available = current["module"]["dice"]["count"].i64_or_zero();
    let spent = deployed
        .max(triggered)
        .min(available)
        .min(rolls.len() as i64)
        .min(rogue_2_difficulty::battle_dice_limit(pkg, current));
    if spent <= 0 {
        return 0;
    }
    let before = resource(player, current);
    current["module"]["dice"]["count"] = json!(available - spent);
    rogue_2_combat::on_spend_dice(pkg, current, spent);
    rogue_2_modes::progress(pkg, current, player, "ITEM_COST", "DICE_POINT", spent);
    resources(player, current, before);
    if let Some(highest) = rolls[..spent as usize].iter().filter_map(Value::as_i64).max() {
        rolled(pkg, player, highest);
    }
    spent
}

fn reward_scene(scene: &str, rng_seed: u64, extra: bool) -> Option<Value> {
    let (tier, branch) = scene
        .strip_prefix("scene_ro2_taskreward")?
        .split_once('_')?;
    let ids = match (tier, branch) {
        ("1" | "2" | "3", "enter") => pick_n(
            rng_seed,
            &(1..=5)
                .map(|n| format!("choice_ro2_taskreward{tier}_{n}"))
                .collect::<Vec<_>>(),
            3,
        ),
        ("1" | "2" | "3", "1") if extra => vec![
            format!(
                "choice_ro2_taskreward{tier}_{}",
                if tier == "3" { 12 } else { 13 }
            ),
            "choice_leave".into(),
        ],
        ("1" | "2", "2") => pick_n(
            rng_seed,
            &(8..=12)
                .map(|n| format!("choice_ro2_taskreward{tier}_{n}"))
                .collect::<Vec<_>>(),
            3,
        ),
        ("3", "2") => pick_n(
            rng_seed,
            &(8..=11)
                .map(|n| format!("choice_ro2_taskreward3_{n}"))
                .collect::<Vec<_>>(),
            3,
        ),
        _ => vec!["choice_leave".into()],
    };
    let choices: Map<String, Value> = ids.iter().map(|id| (id.clone(), json!(1))).collect();
    let additional: Map<String, Value> = ids
        .into_iter()
        .map(|id| (id, json!({"rewards":[]})))
        .collect();
    Some(json!({"id":scene,"choices":choices,"choiceAdditional":additional,"independent":true}))
}

pub(in crate::rlv2) fn reward_items(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    choice: &str,
    event: &str,
    items: &mut Vec<(String, i64)>,
) {
    let Some((tier, option)) = choice
        .strip_prefix("choice_ro2_taskreward")
        .and_then(|id| id.split_once('_'))
    else {
        return;
    };
    match (tier, option) {
        ("2", "2" | "9") => {
            let tickets = item_pool(detail, THEME, "ticket");
            let pool = tickets
                .into_iter()
                .filter(|id| id.starts_with("rogue_2_recruit_ticket_double_"))
                .collect::<Vec<_>>();
            let mut rng = SeededRng::new(random::keyed(state, current, "commission-item", &format!("{event}|{choice}")));
            if let Some(id) = pool.get(rng_below(&mut rng, pool.len())) {
                items.push((id.clone(), 1));
            }
        }
        ("3", "3" | "9") => {
            if !items.iter().any(|(id, _)| id == "rogue_2_population") {
                items.push(("rogue_2_population".into(), 3));
            }
            items.push(("rogue_2_recruit_ticket_all".into(), 1));
        }
        ("3", "5" | "11") => {
            *items = vec![("rogue_2_gold".into(), 8), ("rogue_2_key".into(), 2)];
        }
        ("3", "1" | "8") => {
            let mut pool = super::super::rogue_2_archive::pool(state, pkg, detail, current, "relic");
            pool.retain(|id| !has_relic(current, id));
            let relics = some_or!(detail.list("Items"), return);
            let rare: std::collections::BTreeSet<_> = (0..relics.len())
                .filter_map(|i| {
                    let row = relics.table(i)?.table("Value")?;
                    (row.i64("Rarity") == Some(4))
                        .then(|| row.str("Id"))
                        .flatten()
                })
                .collect();
            pool.retain(|id| rare.contains(id.as_str()));
            let mut rng = SeededRng::new(random::keyed(state, current, "commission-item", &format!("{event}|{choice}")));
            if let Some(id) = pool.get(rng_below(&mut rng, pool.len())) {
                *items = vec![(id.clone(), 1)];
            }
        }
        _ => {}
    }
}

pub(in crate::rlv2) fn continue_reward(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    event: &mut Value,
) {
    let seq = event["index"].str_or_empty().to_owned();
    let scene = some_or!(event.pointer_mut("/content/scene"), return);
    if !scene["id"]
        .as_str()
        .is_some_and(|id| id.starts_with("scene_ro2_taskreward"))
    {
        return;
    }
    let extra = native_growth::run(state, pkg, THEME, Growth::CommissionExtra) > 0
        && pkg.rogue_detail(THEME).is_some_and(|detail| {
            current["inventory"]["relic"].object_values().any(|relic| {
                relic["used"] != true && relic["id"].as_str().is_some_and(|id| {
                    detail.dict_record("BandRef", id).is_some()
                        && detail.dict_record("Items", id).and_then(|item| item.str("Name")) == Some("心胜于物分队")
                })
            })
        });
    if let Some(reward) = scene["id"]
        .as_str()
        .and_then(|id| reward_scene(id, random::keyed(state, current, "commission-menu", &seq), extra))
    {
        *scene = reward;
    }
}

pub fn node_mission(
    state: &mut PlayerState,
    pkg: &Package,
    action: NodeMissionAction,
) -> RuleResult<bool> {
    RuleError::reject_if(current_theme(state).as_deref() != Some(THEME), "当前没有水月与深蓝之树对局")?;
    let mut player = state.run_part("player")
        .unwrap_or_default();
    let status = player["nodeMission"]["state"].as_i64();
    match action {
        NodeMissionAction::CloseTip
            if status == Some(1) && player["nodeMission"]["tip"].as_bool() != Some(true) =>
        {
            state.set_value(
                &["rlv2", "current", "player", "nodeMission", "tip"],
                json!(true),
            )?;
        }
        NodeMissionAction::GiveUp if matches!(status, Some(0 | 1)) => {
            state.set_value(STATUS, Value::Null)?;
        }
        NodeMissionAction::Confirm if status == Some(1) => {
            if player["state"].as_str() != Some("WAIT_MOVE")
                || player["pending"]
                    .as_array()
                    .is_none_or(|events| !events.is_empty())
            {
                return Err(RuleError::bad_request("当前无法提交地区委托"));
            }
            let id = player["nodeMission"]["id"].str_or_empty();
            let detail = pkg.rogue_detail(THEME).or_internal("地区委托配置缺失")?;
            let row = tasks(&detail)
                .find(|row| row.str("TaskId") == Some(id)).or_internal("地区委托配置缺失")?;
            let seq = next_event_index(state)?;
            let current = common::require_current(state)?;
            let roll = random::keyed(state, &current, "commission-menu", &format!("e_{seq}"));
            let reward = row
                .str("RewardSceneId")
                .and_then(|id| reward_scene(id, roll, false)).or_internal("地区委托缺少领奖场景")?;
            player["nodeMission"]["state"] = json!(2);
            let mut pending = PendingQueue::take(&mut player);
            pending.prepend(pending_event("SCENE", seq, json!({ "scene": reward })));
            pending.resume(&mut player);
            state.save_part("player", player)?;
            run_counter_add(state, &["nodeMissions"], 1);
        }
        _ => return Ok(false),
    }
    Ok(true)
}
