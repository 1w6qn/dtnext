use super::events::choice_status;
use super::*;

pub(super) fn cleared_node(state: &mut PlayerState, group: &Group<'_>, node: &str) -> bool {
    if let Some(battle) = group.battles.get(node) {
        return battle
            .str("StageId")
            .is_some_and(|stage| stage_cleared(state, stage));
    }
    step(state, "nodes", node) == DONE
}

pub(super) fn zone_ready(
    state: &mut PlayerState,
    group: &Group<'_>,
    package: &Package,
    now: i64,
    zone: &str,
) -> bool {
    group.zone_open(package, zone, now)
        && group.zones[zone].nonempty_str("UnlockPlaceId")
            .is_none_or(|place| {
                group.nodes.iter().any(|(&id, row)| {
                    row.str("PlaceId") == Some(place)
                        && row.i64("NodeType") == Some(ENDING)
                        && cleared_node(state, group, id)
                })
            })
}

pub(super) fn node_unlockable(
    state: &mut PlayerState,
    group: &Group<'_>,
    node: &str,
    row: Record<'_>,
) -> bool {
    if step(state, "nodes", node) >= AVAILABLE || cleared_node(state, group, node) {
        return true;
    }
    if row
        .str("PlaceId")
        .is_some_and(|place| place.starts_with("p5_"))
    {
        return mirror_node_ready(state, group, node, row);
    }
    if group.treasures.get(node).is_some_and(|treasure| {
        list_strings(treasure.list("MissionIdList")).any(|id| {
            group.mission(id).is_some_and(|mission| {
                matches!(
                    mission.str("Template"),
                    Some("CompleteAnyStage" | "CompleteStageAct")
                ) && mission
                    .list("Param")
                    .and_then(|params| params.str(1))
                    .is_some_and(|stage| stage_cleared(state, stage))
            })
        })
    }) {
        return true;
    }
    let mut incoming = group
        .mainline
        .values()
        .filter(|rule| rule.str("FocusNodeId") == Some(node));
    let ready = |state: &mut PlayerState, rule: &Record<'_>| {
        rule.nonempty_str("NodeId")
            .is_none_or(|id| cleared_node(state, group, id))
    };
    if let Some(rule) = incoming.next() {
        return ready(state, rule) || incoming.any(|rule| ready(state, rule));
    }
    // The last map tracks its exploration through choices at the same place.
    let Some((place, rank)) = row.str("PlaceId").zip(row.i64("SortId")) else { return false };
    let mut previous = None;
    for candidate in group.nodes.values().filter(|node| node.str("PlaceId") == Some(place)) {
        let Some(order) = candidate.i64("SortId") else { return false };
        if order < rank && previous.is_none_or(|(best, _)| order >= best) {
            previous = Some((order, candidate));
        }
    }
    if let Some((_, rule)) = previous {
        return rule
            .str("NodeId")
            .is_some_and(|id| cleared_node(state, group, id));
    }
    row.str("ChapterId").is_none_or(|chapter| {
        group.nodes.iter().any(|(&id, candidate)| {
            candidate.str("ChapterId") == Some(chapter) && cleared_node(state, group, id)
        }) || !group.mainline.values().any(|rule| {
            rule.str("FocusNodeId")
                .and_then(|id| group.nodes.get(id))
                .is_some_and(|target| target.str("ChapterId") == Some(chapter))
        })
    })
}

const MIRROR_FORKS: [(&str, &str, &str, &str); 4] = [
    (
        "node_choice5_1",
        "node_battle_s01_a",
        "node_battle_s01_b",
        "node_event5_14",
    ),
    (
        "node_choice5_4",
        "node_battle_s02_a",
        "node_battle_s02_b",
        "node_event5_15",
    ),
    (
        "node_choice5_7",
        "node_battle_s03_a",
        "node_battle_s03_b",
        "node_event5_16",
    ),
    (
        "node_choice5_10",
        "node_battle_s04_a",
        "node_battle_s04_b",
        "node_event5_17",
    ),
];

fn mirror_node_ready(
    state: &mut PlayerState,
    group: &Group<'_>,
    node: &str,
    row: Record<'_>,
) -> bool {
    let Some(rank) = row.i64("SortId") else { return false };
    if rank >= 45 {
        return match rank {
            45 => {
                cleared_node(state, group, MIRROR_FORKS[3].1)
                    || cleared_node(state, group, MIRROR_FORKS[3].2)
            }
            46 => cleared_node(state, group, "node_choice5_13"),
            47 => cleared_node(state, group, "node_event5_13"),
            _ => cleared_node(state, group, "node_battle_s05"),
        };
    }
    let Some((part, step_in_part)) = rank
        .checked_sub(1)
        .filter(|&n| n >= 0)
        .map(|n| (n as usize / 11, n % 11))
    else {
        return false;
    };
    let (choice, battle_a, battle_b, alternate) = MIRROR_FORKS[part];
    let won = cleared_node(state, group, battle_a) || cleared_node(state, group, battle_b);
    let selection = choice_status(state, choice);
    let chose = |idx| selection.get(idx).and_then(Value::as_i64) == Some(DONE);
    let option_event = |offset| format!("node_event5_{}", part * 3 + offset);
    let option_choice = |offset| format!("node_choice5_{}", part * 3 + offset);
    match step_in_part {
        0 => {
            part == 0
                || cleared_node(state, group, MIRROR_FORKS[part - 1].1)
                || cleared_node(state, group, MIRROR_FORKS[part - 1].2)
        }
        1 => cleared_node(state, group, choice),
        2 => won,
        3 => cleared_node(state, group, alternate) && !chose(0),
        4 => cleared_node(state, group, &option_choice(2)),
        5 => cleared_node(state, group, alternate) && !chose(1),
        6 => cleared_node(state, group, &option_choice(3)),
        7 | 8 => {
            let branch = usize::from(node == battle_b);
            (chose(branch) && cleared_node(state, group, &option_event(1)))
                || cleared_node(state, group, &option_event(branch + 2))
        }
        9 => cleared_node(state, group, battle_a),
        10 => cleared_node(state, group, battle_b),
        _ => false,
    }
}

pub(super) fn place_zone<'a>(group: &Group<'a>, place: &str) -> RuleResult<&'a str> {
    group
        .places
        .get(place).and_then(|row| row.str("ZoneId")).or_bad_request("愚人号地点不存在")
}

pub(super) fn require_node(
    state: &mut PlayerState,
    group: &Group<'_>,
    package: &Package,
    now: i64,
    place: &str,
    node: &str,
) -> RuleResult {
    let zone = place_zone(group, place)?;
    let row = group
        .nodes
        .get(node)
        .copied().filter(|row| row.str("PlaceId") == Some(place)).or_bad_request("愚人号节点与地点不匹配")?;
    if !zone_ready(state, group, package, now, zone)
        || step(state, "places", place) != DONE
        || !node_unlockable(state, group, node, row)
    {
        return Err(RuleError::bad_request("愚人号节点尚未解锁"));
    }
    Ok(())
}
