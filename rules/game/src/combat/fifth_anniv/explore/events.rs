use super::journey::{ability_map, meets, target_available, update_broadcasts};
use super::missions::{advance_missions, Progress};
use super::*;

// 官表只有选项文案；首节点实测之外的属性变化按各阶段危机阈值拟合。
fn choice_values(id: &str, event_id: &str, stage: usize) -> (AbilityValues, AbilityValues) {
    let rank = stage.min(3);
    if event_id == "eventSerial_1_1" {
        return (ability_map([2; 3]), ability_map([10; 3]));
    }
    if rank == 0 {
        let observed = match id {
            "eventChoice_1_1_3" => Some(([11, 1, 6], [6, 5, 5])),
            "eventChoice_1_1_21" => Some(([3, 11, 2], [7, 3, 2])),
            "eventChoice_1_1_1" => Some(([1, 2, 8], [3, 3, 4])),
            "eventChoice_0_4_1" => Some(([8, 3, 1], [3, 4, 4])),
            "eventChoice_0_4_21" => Some(([2, 11, 2], [7, 2, 3])),
            "eventChoice_0_4_3" => Some(([2, 5, 11], [5, 3, 6])),
            _ => None,
        };
        if let Some((delta, condition)) = observed {
            return (ability_map(delta), ability_map(condition));
        }
    }
    let gains = [10, 15, 32, 57];
    let requirements = [6, 25, 60, 140];
    let option = id.rsplit('_').next().unwrap_or_default();
    let (reward, requirement) = match option {
        "1" => (gains[rank] * 9 / 10, requirements[rank] * 4 / 5),
        "3" => (gains[rank] * 5 / 4, requirements[rank] * 5 / 4),
        _ => (gains[rank], requirements[rank]),
    };
    let primary = match option {
        "1" => 0,
        "2" | "21" | "22" | "23" => 1,
        _ => 2,
    };
    let mut delta = [reward / 3; 3];
    delta[primary] = reward;
    delta[(primary + 1) % 3] = reward / 2;
    if event_id.starts_with("eventSerial_") {
        delta[primary] = reward * 3 / 2;
        // 各系列的首个事件写明了最终任务主要提升的能力。
        let specialty = match event_id {
            "eventSerial_1_3" => 0,
            "eventSerial_2_4" => 1,
            "eventSerial_3_5" => 2,
            _ => primary,
        };
        delta.swap(primary, specialty);
    }
    let mut condition = [requirement / 2; 3];
    condition[primary] = requirement;
    (ability_map(delta), ability_map(condition))
}

fn chance(abilities: &AbilityValues, condition: &AbilityValues) -> f64 {
    if meets(abilities, condition) {
        return 1.0;
    }
    // 首节点样本 [62, 9, 8] 对需求 [10, 10, 10] 给出 70%。
    let shortage = condition
        .iter()
        .filter(|(_, required)| **required > 0)
        .map(|(key, required)| {
            let current = abilities.get(key).copied().unwrap_or(0).max(0);
            required.saturating_sub(current).max(0) as f64 / *required as f64
        })
        .sum::<f64>();
    ((1.0 - shortage) * 10.0).round().clamp(1.0, 9.0) / 10.0
}

pub(super) fn event_node(content: &Content<'_>, game: &Game, rng: &mut u64) -> RuleResult<Node> {
    let stage = content
        .stages
        .get(&game.state.stage_id).or_internal("隐秘战线阶段不存在")?;
    let stage_num = stage.require_i64("StageNum")?.max(0) as usize;
    let mut candidates = content
        .events
        .keys()
        .filter(|id| id.starts_with("event_"))
        .cloned()
        .collect::<Vec<_>>();
    let mut events = Vec::new();
    let chains = [(1, 3), (2, 4), (3, 5)];
    for (chain, length) in chains {
        if stage_num + 1 < chain {
            continue;
        }
        let next = (1..=length)
            .map(|part| format!("eventSerial_{chain}_{part}"))
            .find(|id| !game.log.pass_events.contains(id));
        if let Some(id) = next.filter(|id| content.events.contains_key(id)) {
            let started = game
                .log
                .pass_events
                .contains(&format!("eventSerial_{chain}_1"));
            if started || (chain == (stage_num + 1).min(3) && game.state.stage_node_index == 0) {
                events.push(id);
            } else {
                candidates.push(id);
            }
        }
    }
    while events.len() < 3 && !candidates.is_empty() {
        let index = crate::random::index(rng, candidates.len());
        events.push(candidates.swap_remove(index));
    }
    let mut choices = Vec::new();
    for event_id in &events {
        let event = content
            .events
            .get(event_id).or_internal("隐秘战线事件配置缺失")?;
        let mut options = str_list(event, "ChoiceIds");
        let flexible = options
            .iter()
            .filter(|id| {
                id.starts_with("eventChoice_")
                    && id
                        .rsplit_once('_')
                        .is_some_and(|(_, suffix)| matches!(suffix, "21" | "22" | "23"))
            })
            .cloned()
            .collect::<Vec<_>>();
        if !flexible.is_empty() {
            options.retain(|id| !flexible.contains(id));
            options.insert(
                1,
                flexible[crate::random::index(rng, flexible.len())].clone(),
            );
        }
        let mut event_choices = Vec::new();
        for choice_id in options {
            if content
                .choices
                .get(&choice_id)
                .and_then(|row| row.str("EventId"))
                != Some(event_id.as_str())
            {
                return Err(RuleError::internal("隐秘战线事件选项配置无效"));
            }
            let (abilities_delta, abilities_condition) =
                choice_values(&choice_id, event_id, stage_num);
            let success_rate = chance(&game.state.abilities, &abilities_condition);
            event_choices.push(Choice {
                event_id: event_id.clone(),
                choice_id,
                abilities_delta,
                abilities_condition,
                success_rate,
            });
        }
        event_choices.sort_by_key(|choice| {
            ABILITIES
                .iter()
                .enumerate()
                .max_by_key(|(_, key)| choice.abilities_delta.get(**key).copied().unwrap_or(0))
                .map_or(0, |(index, _)| index)
        });
        choices.extend(event_choices);
    }
    RuleError::internal_if(choices.is_empty(), "隐秘战线事件池为空")?;
    Ok(Node {
        kind: NodeKind::Event,
        event: Some(EventNode { events, choices }),
    })
}

pub struct EventResult {
    pub success: bool,
    pub abilities_delta: AbilityValues,
    pub choice_chose: String,
}

pub(super) fn select_event(
    explore: &mut Explore,
    content: &Content<'_>,
    index: usize,
    rng: &mut u64,
) -> RuleResult<EventResult> {
    let game = explore
        .game
        .as_mut().or_bad_request("隐秘战线尚未开始")?;
    RuleError::reject_if(game.state.state != Phase::FinishNode || game.node.kind != NodeKind::Event, "当前不是隐秘战线事件决策")?;
    let choice = game
        .node
        .event
        .as_ref().and_then(|event| event.choices.get(index)).or_bad_request("隐秘战线选项不存在")?;
    let success = (next_u64(rng) % 10_000) as f64 / 10_000.0 < choice.success_rate;
    let mut delta = AbilityValues::new();
    let event_id = choice.event_id.clone();
    let choice_id = choice.choice_id.clone();
    if success {
        for (key, change) in &choice.abilities_delta {
            let value = game.state.abilities.entry(key.clone()).or_default();
            let new = value.saturating_add(*change).clamp(0, ABILITY_MAX);
            delta.insert(key.clone(), new - *value);
            *value = new;
        }
        if !game.log.pass_events.contains(&event_id) {
            game.log.pass_events.push(event_id.clone());
        }
    }
    advance_missions(
        &mut explore.outer,
        content,
        Progress::Event(success.then_some(&event_id)),
    );
    advance_missions(
        &mut explore.outer,
        content,
        Progress::Abilities(&game.state.abilities),
    );
    game.state.stage_node_index += 1;
    update_broadcasts(game, content, rng);
    let total = content
        .stages
        .get(&game.state.stage_id)
        .and_then(|row| row.i64("EventCount")).or_internal("隐秘战线阶段决策数缺失")?;
    if game.state.stage_node_index as i64 >= total {
        game.node = Node {
            kind: NodeKind::Check,
            event: None,
        };
        if !game
            .state
            .targets
            .iter()
            .any(|id| target_available(content, game, id))
        {
            game.state.state = Phase::Fail;
        }
    } else {
        game.node = event_node(content, game, rng)?;
    }
    Ok(EventResult {
        success,
        abilities_delta: delta,
        choice_chose: choice_id,
    })
}
