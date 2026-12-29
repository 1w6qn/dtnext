use super::archive::collection_archive_open;
use super::*;

pub fn reward_group(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    group_id: &str,
) -> RuleResult<Vec<RewardBundle>> {
    let Some(Value::Object(group)) = state.get(&[REVIEW, "groups", group_id]) else {
        return Ok(Vec::new());
    };
    let claimed = group.field_i64("rts").is_some_and(|value| value > 0);
    if claimed {
        return Ok(Vec::new());
    }
    let package = package.or_internal("内容包未加载，无法发放剧情回顾奖励")?;
    let definition = some_or!(package.story_review(group_id), return Ok(Vec::new()));
    if is_story_collection(&definition)
        && !review_exchange_available(state, package, group_id, &definition, now)
    {
        return Ok(Vec::new());
    }
    let required = some_or!(definition.list("InfoUnlockDatas"), return Ok(Vec::new()));
    let unlocked: BTreeSet<&str> = group.field_array("stories")
        .into_iter()
        .flatten()
        .filter_map(|story| story.field_str("id"))
        .collect();
    for index in 0..required.len() {
        let story_id = some_or!(required.table(index).and_then(|story| story.str("StoryId")), return Ok(Vec::new()));
        if !unlocked.contains(story_id) {
            return Ok(Vec::new());
        }
    }
    let list = definition.table_list_or_empty("Rewards").or_internal("剧情组奖励列表无效")?;
    let rewards = RewardBundle::from_list(package, list)?;
    if rewards.is_empty() {
        return Ok(Vec::new());
    }
    let items = grant_rewards(state, Some(package), now, &rewards)?;
    state.set_value_with_delta_root(&[REVIEW], &["groups", group_id, "rts"], json!(now))?;
    state.record_rule("解锁全部剧情后领取剧情组奖励");
    Ok(items)
}

pub fn trail_reward(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    group_id: &str,
    reward_ids: &[String],
) -> RuleResult<RestoreRewardOutcome> {
    collect_trail_rewards(state, package, now, group_id, Selection::List(reward_ids))
        .map(|(_, outcome)| outcome)
}

pub(super) fn collect_trail_rewards(
    state: &mut PlayerState, package: Option<&Package>, now: i64, group_id: &str, selection: Selection<'_>,
) -> RuleResult<(usize, RestoreRewardOutcome)> {
    let package = some_or!(package, return Ok(Default::default()));
    let trial = some_or!(trial_group(package, group_id), return Ok(Default::default()));
    if trial.require_i64("RewardStartTime")? > now {
        return Ok(Default::default());
    }
    let reward_defs = some_or!(trial.list("RewardList"), return Ok(Default::default()));
    let Some(definition) = package.story_review(group_id) else {
        return Ok(Default::default());
    };
    if !collection_archive_open(group_id, &definition, now) {
        return Ok(Default::default());
    }
    let story_defs = some_or!(definition.list("InfoUnlockDatas"), return Ok(Default::default()));
    let configured: BTreeSet<&str> = (0..story_defs.len())
        .filter_map(|index| story_defs.table(index).and_then(|story| story.str("StoryId")))
        .collect();
    let Some(Value::Object(mut group)) = state.get(&[REVIEW, "groups", group_id]) else {
        return Ok(Default::default());
    };
    let mut pending = Vec::new();
    {
        let claimed: BTreeSet<&str> = match group.get("trailRewards") {
            Some(Value::Array(array)) => array.iter().filter_map(Value::as_str).collect(),
            None => BTreeSet::new(),
            // 不能先发奖再发现无法登记，否则同一奖励可以重复领取。
            Some(_) => return Err(RuleError::internal("剧情回顾试玩领取记录不是数组")),
        };
        let unlocked: BTreeSet<&str> = group.field_array("stories")
            .into_iter()
            .flatten()
            .filter_map(|story| story.field_str("id"))
            .filter(|id| configured.contains(id))
            .collect();
        let mut selected = selection.select_once();
        for reward in reward_defs.records() {
            let trial_id = reward.require_str("TrialRewardId")?;
            if claimed.contains(trial_id) || !selected(trial_id) {
                continue;
            }
            let target = reward.i64("TargetStoryCount").filter(|count| *count >= 0)
                .or_internal("故事集记录修复目标无效")?;
            if unlocked.len() < target as usize {
                continue;
            }
            let item = reward.table("Item").or_internal("故事集记录修复缺少奖励")?;
            pending.push((trial_id, RewardBundle::from_record(package, item)?));
        }
        if pending.is_empty() {
            return Ok(Default::default());
        }
    }
    let claimed = group
        .entry("trailRewards")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .expect("trial reward records were validated");
    let mut prepared = state.fork();
    let mut outcome = RestoreRewardOutcome::default();
    let mut settled = 0;
    for (id, reward) in pending {
        if let Some(applied) = grant_restore_reward(&mut prepared, package, now, &reward)? {
            settled += 1;
            claimed.push(json!(id));
            merge_items(&mut outcome.items, applied.items);
            outcome.push_messages.extend(applied.push_messages);
        }
    }
    if settled > 0 {
        prepared.set_value_with_delta_root(
            &[REVIEW], &["groups", group_id, "trailRewards"], Value::Array(std::mem::take(claimed)),
        )?;
        prepared.record_rule("按已解锁剧情数量领取记录修复奖励");
        *state = prepared;
    }
    Ok((settled, outcome))
}

pub(super) fn story_condition_met(
    state: &mut PlayerState,
    condition: &Record<'_>,
    flags: &Map<String, Value>,
) -> RuleResult<bool> {
    let progress = state.get_i64_or_zero(&["status", "progress"]);
    let min = condition.require_i64("MinProgress")?;
    let max = condition.require_i64("MaxProgress")?;
    if (min >= 0 && progress < min) || (max >= 0 && progress > max) {
        return Ok(false);
    }
    if state.get_i64_or_zero(&["status", "level"])
        < condition.require_i64("MinPlayerLevel")?
    {
        return Ok(false);
    }
    let has_flag = |flag: &str| flags.field_i64(flag).unwrap_or(0) > 0;
    for (field, required) in [("RequiredFlags", true), ("ExcludedFlags", false)] {
        if let Some(flags) = condition.list(field) {
            for index in 0..flags.len() {
                let flag = flags.str(index).or_internal("剧情标记条件无效")?;
                if has_flag(flag) != required {
                    return Ok(false);
                }
            }
        }
    }
    Ok(condition.list("RequiredStages").is_none_or(|stages| {
        (0..stages.len()).all(|i| stages.table(i).is_some_and(|row| stage_matches(state, row)))
    }))
}

pub(super) fn announcement_open(package: &Package, story: Record<'_>, now: i64) -> RuleResult<bool> {
    let trigger = story.table("Trigger").or_internal("剧情缺少触发配置")?;
    let trigger_type = trigger.require_enum("Type", "enum__Torappu_StoryData_Trigger_TriggerType")?;
    if trigger_type != "ACTIVITY_ANNOUNCE" {
        return Ok(true);
    }
    let id = trigger.require_str("Key")?;
    let row = package.activity_info(id).or_internal("剧情公告缺少活动配置")?;
    Ok(match row.require_enum("Type", ACTIVITY_ENUM)? {
        "AVG_ONLY" => {
            ActivityPeriod::Play.contains_with_positive_start(row, now)
                || (id == "act8d2" && april_fool::archive_open_since_2021(package, now))
        }
        "TYPE_ACT17D7" if id == april_fool::RAP_ACTIVITY => {
            april_fool::archive_open_since_2021(package, now)
        }
        "APRIL_FOOL" if april_fool::FAMILIES.contains(&id) => {
            april_fool::family_open(package, id, now, ActivityPeriod::Play)
        }
        _ => true,
    })
}
