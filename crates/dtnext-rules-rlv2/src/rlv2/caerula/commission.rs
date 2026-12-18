use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use super::super::*;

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

fn objective(number: u8) -> i64 {
    match number {
        1 | 2 => 4,
        3 => 15,
        4 | 11 => 3,
        5 => 6,
        6..=9 | 16 | 17 => 2,
        10 => 50,
        13 => 20,
        14 => 10,
        _ => 1,
    }
}

pub(in crate::rlv2) fn offer(detail: &Record<'_>, player: &Value, now: i64, seq: i64) -> Value {
    let mut choices = Map::new();
    let mut additional = Map::new();
    let mut rng = SeededRng::new(seed(now, THEME, &format!("commission|{seq}")));
    let busy = matches!(player["nodeMission"]["state"].as_i64(), Some(0 | 1));
    for (choice, rarity) in [(1, 2), (2, 1), (3, 0)] {
        let mut eligible = tasks(detail)
            .filter(|row| row.i64("TaskRarity").unwrap_or(0) == rarity)
            .filter_map(|row| row.str("TaskId"))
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

pub(in crate::rlv2) fn accept(player: &mut Value, scene: &Value, choice: &str) -> Result<(), RuleError> {
    if scene["id"].as_str() != Some(SCENE) || choice == "choice_ro2_task_4" {
        return Ok(());
    }
    if matches!(player["nodeMission"]["state"].as_i64(), Some(0 | 1)) {
        return Err(RuleError::bad_request("已有待完成的地区委托"));
    }
    let id = scene["choiceAdditional"][choice]["rewards"][0]["id"]
        .as_str()
        .ok_or_else(|| RuleError::internal("地区委托选项缺少任务"))?;
    let number = task_number(id).ok_or_else(|| RuleError::internal("无效地区委托"))?;
    player["nodeMission"] = json!({"id":id,"state":0,"progress":[0,objective(number)],
        "buff":if number == 1 { 6 } else { 0 },"tip":false});
    Ok(())
}

fn advance(player: &mut Value, amount: i64) {
    if amount <= 0 {
        return;
    }
    let task = &mut player["nodeMission"];
    let target = task["progress"][1].as_i64().unwrap_or(1);
    let count = task["progress"][0]
        .as_i64()
        .unwrap_or(0)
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

pub(in crate::rlv2) fn rolled(player: &mut Value, roll: i64) {
    match active(player) {
        Some(12) if roll >= 6 => advance(player, 1),
        Some(19) if roll > 0 => advance(player, 1),
        _ => {}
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

pub(in crate::rlv2) fn runes(player: &Value, runes: &mut Vec<Value>) {
    match active(player) {
        Some(1) => runes.push(json!({"key":"level_char_limit_add","blackboard":[{"key":"value","value":-2}]})),
        Some(2) => runes.push(json!({"key":"enemy_attribute_mul","blackboard":[{"key":"max_hp","value":0.3},{"key":"atk","value":0.3}]})),
        _ => {}
    }
}

fn lineup_condition(pkg: &Package, current: &Value, player: &Value, squad: &Value) -> bool {
    let excluded = match active(player) {
        Some(6) => ["TANK", "WARRIOR"],
        Some(7) => ["CASTER", "SNIPER"],
        Some(8) => ["MEDIC", "SUPPORT"],
        Some(9) => ["PIONEER", "SPECIAL"],
        _ => return true,
    };
    !super::super::jiyuan_mechanics::squad_members(squad).iter().any(|id| {
        let member = &current["troop"]["chars"][id];
        member["currentTmpl"].as_str()
            .and_then(|form| pkg.record(dtnext_rules_core::character::CHAR_PATCH_TABLE, "PatchChars", form))
            .or_else(|| pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, member["charId"].as_str()?))
            .and_then(|row| row.i64("Profession"))
            .and_then(|value| pkg.enum_name("enum__Torappu_ProfessionCategory", value))
            .is_some_and(|profession| excluded.contains(&profession))
    })
}

pub(in crate::rlv2) fn record_lineup(
    state: &mut PlayerState,
    pkg: &Package,
    squad: &Value,
) -> Result<(), RuleError> {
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
                pkg.record("enemy_handbook_table", "EnemyData", id)
                    .and_then(|row| row.list("EnemyTags"))
                    .is_some_and(|tags| (0..tags.len()).any(|i| tags.str(i) == Some("seamonster")))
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
) {
    if outcome.interrupt || outcome.give_up {
        return;
    }
    let Some(rolls) = event["content"]["battle"]["diceRoll"].as_array() else {
        return;
    };
    let Some(card) = caerula_difficulty::battle_dice_card(pkg, current) else {
        return;
    };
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
    let available = current["module"]["dice"]["count"].as_i64().unwrap_or(0);
    let spent = deployed
        .max(triggered)
        .min(available)
        .min(rolls.len() as i64)
        .min(caerula_difficulty::battle_dice_limit(pkg, current));
    if spent <= 0 {
        return;
    }
    let before = resource(player, current);
    current["module"]["dice"]["count"] = json!(available - spent);
    caerula_combat::on_spend_dice(pkg, current, spent);
    caerula_modes::progress(pkg, current, player, "ITEM_COST", "DICE_POINT", spent);
    resources(player, current, before);
    if let Some(highest) = rolls[..spent as usize].iter().filter_map(Value::as_i64).max() {
        rolled(player, highest);
    }
}

fn reward_scene(scene: &str, now: i64, seq: i64, extra: bool) -> Option<Value> {
    let (tier, branch) = scene
        .strip_prefix("scene_ro2_taskreward")?
        .split_once('_')?;
    let rng_seed = seed(now, THEME, &format!("commission-reward|{seq}"));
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
    detail: &Record<'_>,
    current: &Value,
    choice: &str,
    now: i64,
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
            let mut rng = SeededRng::new(seed(now, THEME, choice));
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
            let mut pool = super::super::caerula_archive::pool(state, detail, current, "relic");
            pool.retain(|id| !super::super::blackstream_mechanics::has_relic(current, id));
            let Some(relics) = detail.list("Items") else {
                return;
            };
            let rare: std::collections::BTreeSet<_> = (0..relics.len())
                .filter_map(|i| {
                    let row = relics.table(i)?.table("Value")?;
                    (row.i64("Rarity") == Some(4))
                        .then(|| row.str("Id"))
                        .flatten()
                })
                .collect();
            pool.retain(|id| rare.contains(id.as_str()));
            let mut rng = SeededRng::new(seed(now, THEME, choice));
            if let Some(id) = pool.get(rng_below(&mut rng, pool.len())) {
                *items = vec![(id.clone(), 1)];
            }
        }
        _ => {}
    }
}

pub(in crate::rlv2) fn continue_reward(
    state: &mut PlayerState,
    current: &Value,
    event: &mut Value,
    now: i64,
) {
    let seq = event["index"]
        .as_str()
        .and_then(|id| id.strip_prefix("e_"))
        .and_then(|n| n.parse().ok())
        .unwrap_or_default();
    let Some(scene) = event.pointer_mut("/content/scene") else {
        return;
    };
    if !scene["id"]
        .as_str()
        .is_some_and(|id| id.starts_with("scene_ro2_taskreward"))
    {
        return;
    }
    let unlocked = super::super::caerula_progress::run_development(state);
    let extra = buff_unlocked(unlocked.as_ref(), "rogue_2_outbuff_30")
        && current["inventory"]["relic"]
            .as_object()
            .is_some_and(|relics| {
                relics.values().any(|relic| {
                    relic["id"].as_str().is_some_and(|id| {
                        id.strip_prefix("rogue_2_band_")
                            .and_then(|n| n.parse::<u8>().ok())
                            .is_some_and(|n| (11..=14).contains(&n))
                    })
                })
            });
    if let Some(reward) = scene["id"]
        .as_str()
        .and_then(|id| reward_scene(id, now, seq, extra))
    {
        *scene = reward;
    }
}

pub fn node_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    action: NodeMissionAction,
) -> Result<bool, RuleError> {
    if current_theme(state).as_deref() != Some(THEME) {
        return Err(RuleError::bad_request("当前没有水月与深蓝之树对局"));
    }
    let mut player = state
        .get(&["rlv2", "current", "player"])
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
            let id = player["nodeMission"]["id"].as_str().unwrap_or_default();
            let detail = pkg
                .record(RLV2_TABLE, RLV2_DETAILS, THEME)
                .ok_or_else(|| RuleError::internal("地区委托配置缺失"))?;
            let row = tasks(&detail)
                .find(|row| row.str("TaskId") == Some(id))
                .ok_or_else(|| RuleError::internal("地区委托配置缺失"))?;
            let seq = next_event_index(state)?;
            let reward = row
                .str("RewardSceneId")
                .and_then(|id| reward_scene(id, now, seq, false))
                .ok_or_else(|| RuleError::internal("地区委托缺少领奖场景"))?;
            player["nodeMission"]["state"] = json!(2);
            player["state"] = json!("PENDING");
            player["pending"] =
                json!([{"index":format!("e_{seq}"),"type":"SCENE","content":{"scene":reward}}]);
            state.set_value(&["rlv2", "current", "player"], player)?;
            set_event_seq(state, seq + 1)?;
            run_counter_add(state, &["nodeMissions"], 1);
        }
        _ => return Ok(false),
    }
    Ok(true)
}
