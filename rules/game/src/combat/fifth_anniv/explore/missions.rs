use super::*;

pub(super) enum Progress<'a> {
    Event(Option<&'a str>),
    Target(&'a str, &'a str),
    FinishedGame,
    Abilities(&'a AbilityValues),
}

pub(super) fn advance_missions(outer: &mut Outer, content: &Content<'_>, update: Progress<'_>) {
    for (id, mission) in &mut outer.mission {
        if mission.complete() || mission.state == CLAIMED {
            continue;
        }
        let row = some_or!(content.missions.get(id), continue);
        let args = || str_list(row, "Param");
        let increment = match (row.str("Template"), &update) {
            (Some("FinishEventNTimes"), Progress::Event(_))
            | (Some("FinishGameNTimes"), Progress::FinishedGame) => true,
            (Some("FinishEventX"), Progress::Event(Some(event))) => {
                args().first().is_some_and(|value| value == event)
            }
            (Some("PassTargetX"), Progress::Target(target, _)) => {
                args().first().is_some_and(|value| value == target)
            }
            (Some("PassStageX"), Progress::Target(_, stage)) => {
                args().first().is_some_and(|value| value == stage)
            }
            (Some("ReachAbility"), Progress::Abilities(abilities)) => {
                let args = args();
                args.len() == 6
                    && args[..3].iter().zip(&args[3..]).all(|(key, required)| {
                        required
                            .parse::<i64>()
                            .ok()
                            .is_some_and(|need| abilities.get(key).copied().unwrap_or(0) >= need)
                    })
            }
            _ => false,
        };
        if increment {
            mission.progress[0] = mission.progress[0]
                .saturating_add(1)
                .min(mission.progress[1]);
        }
    }
}

pub(super) fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    outer: &mut Outer,
    content: &Content<'_>,
    ids: &[String],
) -> RuleResult<Vec<RewardBundle>> {
    let mut rewards = Vec::new();
    let mut claimed = BTreeSet::new();
    for id in ids {
        let id = id.as_str();
        let row = content
            .missions
            .get(id).or_bad_request("战线任务不存在")?;
        let mission = some_or!(outer.mission.get(id), continue);
        if mission.state == CLAIMED || !mission.complete() || !claimed.insert(id) {
            continue;
        }
        let items = row.list("Rewards").or_internal("战线任务奖励缺失")?;
        rewards.extend(RewardBundle::try_from_list(package, items)
            .map_err(|_| RuleError::internal("战线任务奖励无效"))?);
    }
    let reward = grant_rewards(state, Some(package), now, &rewards)?;
    for id in claimed {
        if let Some(mission) = outer.mission.get_mut(id) {
            mission.state = CLAIMED;
        }
    }
    Ok(reward)
}
