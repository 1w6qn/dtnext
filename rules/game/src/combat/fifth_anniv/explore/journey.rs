use super::events::event_node;
use super::missions::{advance_missions, Progress};
use super::*;

pub(super) fn ability_map(values: [i64; 3]) -> AbilityValues {
    ABILITIES
        .into_iter()
        .map(str::to_owned)
        .zip(values)
        .collect()
}

pub(super) fn meets(abilities: &AbilityValues, required: &AbilityValues) -> bool {
    required
        .iter()
        .all(|(key, need)| abilities.get(key).copied().unwrap_or(0) >= *need)
}

pub(super) fn target_available(content: &Content<'_>, game: &Game, id: &str) -> bool {
    content.targets.get(id).is_some_and(|target| {
        values(target, "TargetValues").is_ok_and(|need| meets(&game.state.abilities, &need))
            && target.nonempty_str("RequireEventId")
                .is_none_or(|event| game.log.pass_events.iter().any(|id| id == event))
    })
}

pub(super) fn targets(content: &Content<'_>, next: Option<&str>, previous: Option<&str>) -> Vec<String> {
    content
        .targets
        .iter()
        .filter(|(id, row)| {
            row.str("LinkStageId") == next
                && match previous {
                    Some("target_3_1") => {
                        matches!(id.as_str(), "target_4_1" | "target_4_2" | "target_4_3")
                    }
                    Some("target_3_2") => {
                        matches!(id.as_str(), "target_4_2" | "target_4_3" | "target_4_4")
                    }
                    Some("target_3_3") => {
                        matches!(id.as_str(), "target_4_3" | "target_4_4" | "target_4_5")
                    }
                    _ => true,
                }
        })
        .map(|(id, _)| id.clone())
        .collect()
}

pub(super) fn update_broadcasts(game: &mut Game, content: &Content<'_>, rng: &mut u64) {
    let matching = content
        .broadcasts
        .iter()
        .filter(|(_, row)| {
            row.str("StageId") == Some(game.state.stage_id.as_str())
                && row.i64("EventCount") == Some(game.state.stage_node_index as i64)
        })
        .map(|(id, _)| id)
        .collect::<Vec<_>>();
    if !matching.is_empty() {
        game.state
            .broadcast
            .push(matching[crate::random::index(rng, matching.len())].clone());
    }
}

pub(super) fn start_game(
    outer: &Outer,
    content: &Content<'_>,
    group_id: &str,
    heritage: bool,
    now: i64,
    rng: &mut u64,
) -> RuleResult<Game> {
    let group = content
        .groups
        .get(group_id).or_bad_request("隐秘战线小队不存在")?;
    let mut abilities = values(group, "InitialValues")?;
    if let Some(last) = outer.last_game_result.as_ref().filter(|_| heritage) {
        let specialty = group.enum_value("HeritageValueType").or_internal("隐秘战线专长类型无效")? as usize;
        let key = ABILITIES.get(specialty).or_internal("隐秘战线专长配置无效")?;
        let inherited = last
            .heritage_abilities
            .get(*key)
            .copied()
            .unwrap_or(0)
            .clamp(0, HERITAGE_MAX);
        *abilities.entry((*key).to_owned()).or_default() += inherited;
    }
    let stage = content
        .stages
        .get(FIRST_STAGE).or_internal("隐秘战线起始阶段缺失")?;
    let next = stage.str("NextStageId").map(str::to_owned);
    let group_code = format!(
        "{}-{:03X}",
        group.str("Code").unwrap_or_default(),
        next_u64(rng) % 4096
    );
    let points = content
        .stages
        .keys()
        .enumerate()
        .map(|(index, stage_id)| {
            let center = 48.0 + index as f64 * 74.0;
            let jitter = |rng: &mut u64| (next_u64(rng) % 6001) as f64 / 100.0 - 30.0;
            ControlPoint {
                stage_id: stage_id.clone(),
                pos: Position {
                    x: center + jitter(rng),
                    y: center + jitter(rng),
                },
            }
        })
        .collect();
    let mut game = Game {
        state: RunState {
            abilities,
            group_id: group_id.to_owned(),
            group_code,
            state: Phase::FinishNode,
            targets: targets(content, next.as_deref(), None),
            stage_id: FIRST_STAGE.to_owned(),
            next_stage_id: next,
            stage_node_index: 0,
            broadcast: Vec::new(),
            block_stage_id: None,
            start_ts: now,
        },
        map: RunMap {
            display: DisplayMap {
                node_seed: (next_u64(rng) & i32::MAX as u64) as u32,
                path_seed: (now.max(0) as u64 & i32::MAX as u64) as u32,
                control_points: points,
            },
        },
        log: RunLog::default(),
        node: Node {
            kind: NodeKind::None,
            event: None,
        },
    };
    update_broadcasts(&mut game, content, rng);
    game.node = event_node(content, &game, rng)?;
    Ok(game)
}

pub(super) fn select_target(
    explore: &mut Explore,
    player: &mut PlayerState,
    content: &Content<'_>,
    index: usize,
) -> RuleResult {
    let game = explore
        .game
        .as_mut().or_bad_request("隐秘战线尚未开始")?;
    RuleError::reject_if(game.state.state != Phase::FinishNode || game.node.kind != NodeKind::Check, "当前不是隐秘战线危机决策")?;
    let target_id = game
        .state
        .targets
        .get(index)
        .filter(|id| target_available(content, game, id)).or_bad_request("未满足隐秘战线危机条件")?
        .clone();
    let target = &content.targets[&target_id];
    let stage = target.str("LinkStageId").or_internal("隐秘战线危机未指定阶段")?;
    advance_missions(
        &mut explore.outer,
        content,
        Progress::Target(&target_id, stage),
    );
    game.log.pass_targets.push(target_id);
    game.state.block_stage_id = target
        .str("LockedLevelId")
        .filter(|gate| !gate.is_empty() && !passed(player, gate))
        .map(str::to_owned);
    game.state.state = if target.require_bool("IsEnd")? {
        Phase::Win
    } else {
        Phase::WaitConfirm
    };
    Ok(())
}

pub(super) fn next_stage(
    game: &mut Game,
    player: &mut PlayerState,
    content: &Content<'_>,
    rng: &mut u64,
) -> RuleResult {
    let id = game
        .log
        .pass_targets
        .last().or_bad_request("尚未选择隐秘战线危机方案")?;
    let target = content
        .targets
        .get(id).or_internal("隐秘战线危机不存在")?;
    if let Some(gate) = target
        .str("LockedLevelId")
        .filter(|gate| !gate.is_empty() && !passed(player, gate))
    {
        game.state.block_stage_id = Some(gate.to_owned());
        game.state.state = Phase::Blocking;
        return Ok(());
    }
    let stage_id = target.str("LinkStageId").or_internal("隐秘战线危机未指定阶段")?;
    let stage = content
        .stages
        .get(stage_id).or_internal("隐秘战线阶段不存在")?;
    game.state.block_stage_id = None;
    if game.state.stage_id != stage_id {
        crate::system_push::enqueue(player, "exploreUnlockNewStage", json!({"stageId":stage_id}))?;
    }
    game.state.stage_id = stage_id.to_owned();
    game.state.next_stage_id = stage.str("NextStageId").map(str::to_owned);
    game.state.targets = targets(content, game.state.next_stage_id.as_deref(), Some(id));
    game.state.stage_node_index = 0;
    game.state.state = Phase::FinishNode;
    update_broadcasts(game, content, rng);
    game.node = event_node(content, game, rng)?;
    Ok(())
}

pub(super) fn settle(explore: &mut Explore, content: &Content<'_>) -> RuleResult {
    let game = some_or!(explore.game.take(), return Ok(()));
    let success = match game.state.state {
        Phase::Win => true,
        Phase::Fail => false,
        _ => return Err(RuleError::bad_request("隐秘战线行动尚未结束")),
    };
    let reached = game
        .state
        .next_stage_id
        .as_deref()
        .unwrap_or(&game.state.stage_id);
    let mut path = game.map.display;
    if let Some(index) = path
        .control_points
        .iter()
        .position(|point| point.stage_id == reached)
    {
        path.control_points.truncate(index + 1);
    }
    explore
        .outer
        .history_paths
        .push(HistoryPath { success, path });
    let extra = explore
        .outer
        .history_paths
        .len()
        .saturating_sub(content.history_limit);
    explore.outer.history_paths.drain(..extra);
    explore.outer.last_game_result = Some(GameResult {
        group_id: game.state.group_id,
        group_code: game.state.group_code,
        heritage_abilities: game
            .state
            .abilities
            .into_iter()
            .map(|(key, value)| (key, value.clamp(0, HERITAGE_MAX)))
            .collect(),
    });
    if success {
        advance_missions(&mut explore.outer, content, Progress::FinishedGame);
    }
    Ok(())
}
