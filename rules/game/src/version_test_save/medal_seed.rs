use dtnext_rules_core::prelude::*;
use dtnext_rules_core::{
    activity::window::ActivityPeriod,
    medal::{
        entry_done, medal_defs, saved_progress, write_medal_progress, MedalDefs, MedalGoal,
        MedalGroups, MEDAL_CONTAINER, MEDAL_TABLE,
    },
    reward::ITEM_TYPE_ENUM,
    str_list,
};

use crate::{medal::reward_medal_v2, medal_progress::refresh_medals};

fn visible_and_available(
    package: &Package,
    id: &str,
    definition: Record<'_>,
    defs: &MedalDefs,
    now: i64,
) -> bool {
    if !defs.by_id(id).is_some_and(|def| def.available_at(now)) {
        return false;
    }
    if definition.str("MedalType") == Some("activityMedal") {
        let ids = defs.groups.activities.get(id);
        let linked = ids.into_iter().flatten().any(|activity| {
            ActivityPeriod::Play.is_open_with_positive_start(package, activity, now)
        });
        if linked || ids.is_some_and(|ids| !ids.is_empty()) {
            return linked;
        }
        // 旧包缺少关联表时只接受指向有效活动的显式参数。
        return str_list(&definition, "UnlockParam").first().is_some_and(|activity| {
            package.activity_info(activity).is_some()
                && ActivityPeriod::Play.is_open_with_positive_start(package, activity, now)
        });
    }
    true
}

fn sole_safe_reward_group(package: &Package, definition: Record<'_>) -> Option<String> {
    let groups = definition.list("MedalRewardGroup")?;
    if groups.len() != 1 { return None; }
    let group = groups.table(0)?;
    let id = group.nonempty_str("GroupId")?;
    let items = group.list("ItemList")?;
    if items.len() == 0 { return None; }
    for i in 0..items.len() {
        let item = items.table(i)?;
        item.nonempty_str("Id")?;
        item.i64("Count").filter(|&count| count > 0)?;
        package.enum_name(ITEM_TYPE_ENUM, item.i64("Type")?)?;
    }
    Some(id.to_owned())
}

fn run_ordinary_recruitments(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    first_count: i64,
    target: i64,
) -> RuleResult {
    use dtnext_rules_core::tables::GACHA_TABLE;
    use dtnext_state::WalletCurrency;

    let count = target.saturating_sub(first_count);
    if count <= 0
        || state.wallet_balance(WalletCurrency::RecruitLicense) < count
        || state.wallet_balance(WalletCurrency::InstantFinishTicket) < count
    {
        return Ok(());
    }
    const SEED: u64 = 0x4454_4E45_5854_0001;
    let Some(pool) = package.root(GACHA_TABLE)
        .and_then(|root| root.table("RecruitPool")) else { return Ok(()); };
    let max_minutes = pool.table("RecruitConstants")
        .and_then(|rules| rules.i64("MaxRecruitTime")).or_internal("公开招募时长上限缺失")?;
    let Some(duration) = pool.list("RecruitTimeTable").and_then(|times| {
        times.records().filter_map(|row| row.i64("TimeLength"))
            .filter(|minutes| (60..=max_minutes).contains(minutes))
            .min().and_then(|minutes| minutes.checked_mul(60))
    }) else { return Ok(()); };

    crate::sync_normal_gacha(state, Some(package), now, SEED)?;
    let Some(slot) = state.object_keys(&["recruit", "normal", "slots"]).unwrap_or_default()
        .into_iter()
        .filter(|id| state.get_i64(&["recruit", "normal", "slots", id, "state"]) == Some(1))
        .filter_map(|id| id.parse::<i64>().ok())
        .min() else { return Ok(()); };

    for completed in first_count..target {
        let nonce = SEED.wrapping_add(((completed as u64) + 1) << 1);
        crate::normal_gacha(state, package, now, slot, &[], duration, nonce)?;
        crate::boost_normal_gacha(state, Some(package), now, slot)?;
        crate::finish_normal_gacha(state, package, now, slot, nonce.rotate_left(11))?;
    }
    Ok(())
}

fn complete_reward_bearing_recruitment_medals(
    state: &mut PlayerState,
    package: &Package,
    ids: &[String],
    defs: &MedalDefs,
    now: i64,
) -> RuleResult {
    use dtnext_rules_core::medal::counter_value;

    const MAX_TEMPLATE_RECRUITMENTS: i64 = 1_000;
    let target = ids.iter().filter_map(|id| {
        let def = package.medal(id)?;
        if def.str("Template") != Some("RecruitCount")
            || !visible_and_available(package, id, def, defs, now)
            || sole_safe_reward_group(package, def).is_none()
        {
            return None;
        }
        str_list(&def, "UnlockParam").first()?.parse::<i64>().ok()
    }).filter(|target| (1..=MAX_TEMPLATE_RECRUITMENTS).contains(target))
        .max().unwrap_or(0);
    let completed = counter_value(state, "RecruitCount");
    run_ordinary_recruitments(state, package, now, completed, target)
}

// 只合并已证实的勋章条目。临时计数、待推送项和其他状态不进入模板。
pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let Some(ids) = package.keys(MEDAL_TABLE, MEDAL_CONTAINER) else { return Ok(()); };
    let defs = medal_defs(package, now);
    let mut draft = state.fork();
    complete_reward_bearing_recruitment_medals(&mut draft, package, &ids, &defs, now)?;
    // 奖励可触发其他勋章，只有新增勋章或领取记录才需继续。
    loop {
        let mut evaluation = draft.fork();
        refresh_medals(&mut evaluation, package, now)?;
        let mut changed = false;
        // 集齐关系须在本轮处理，下一轮不会再将已接纳的前置章视作新增。
        loop {
            let mut added = false;
            for id in &ids {
                let path = ["medal", "medals", id];
                let Some(def) = package.medal(id) else { continue };
                if !visible_and_available(package, id, def, &defs, now)
                    || draft.get_i64(&["medal", "medals", id, "fts"]).unwrap_or(0) > 0
                {
                    continue;
                }
                let Some(row) = evaluation.get(&path) else { continue };
                if !row["fts"].as_i64().is_some_and(|time| time > 0 && time <= now)
                    || str_list(&def, "PreMedalIdList").iter().any(|pre| {
                        draft.get_i64(&["medal", "medals", pre, "fts"]).unwrap_or(0) <= 0
                    })
                {
                    continue;
                }
                draft.set_value(&path, row)?;
                added = true;
            }
            if !added { break; }
            changed = true;
        }
        for id in &ids {
            let Some(def) = package.medal(id) else { continue };
            if !visible_and_available(package, id, def, &defs, now)
                || draft.get_i64(&["medal", "medals", id, "fts"]).unwrap_or(0) <= 0
                || draft.get_i64(&["medal", "medals", id, "rts"]).unwrap_or(-1) != -1
            {
                continue;
            }
            if let Some(group) = sole_safe_reward_group(package, def) {
                let mut payment = draft.fork();
                if reward_medal_v2(&mut payment, package, now, id, &group)
                    .is_ok_and(|receipt| receipt.finished && !receipt.items.is_empty())
                {
                    draft = payment;
                    changed = true;
                }
            }
        }
        if !changed { break; }
    }
    seed_public_collection(&mut draft, package, &ids, &defs, now)?;
    *state = draft;
    Ok(())
}

fn historical_event_status(
    package: &Package, id: &str, definition: Record<'_>, public: &MedalGroups, now: i64,
) -> Option<bool> {
    use dtnext_rules_core::activity::window::ActivityWindow;
    let started = |activity: &str| -> Option<bool> {
        let record = package.activity_info(activity)?;
        Some(ActivityWindow::validated(record).is_some_and(|window| window.bounds().0 <= now))
    };
    if let Some(linked) = public.activities.get(id) {
        return Some(linked.iter().any(|id| started(id) == Some(true)));
    }
    let short = id.strip_prefix("medal_activity_").and_then(|name| {
        let (source, suffix) = name.rsplit_once('_')?;
        suffix.bytes().all(|c| c.is_ascii_digit()).then_some(source)
    });
    let mut observed = false;
    for activity in str_list(&definition, "UnlockParam").into_iter()
        .chain(short.into_iter().flat_map(|id| [id.to_owned(), format!("act{id}")]))
    {
        match started(&activity) {
            Some(true) => return Some(true),
            Some(false) => observed = true,
            None => {}
        }
    }
    observed.then_some(false)
}

fn historically_collectible(
    package: &Package,
    id: &str,
    definition: Record<'_>,
    public: &MedalGroups,
    now: i64,
) -> bool {
    let Some(category) = definition.str("MedalType").filter(|category| public.categories.contains(*category)) else {
        return false;
    };
    if definition.str("MedalName").is_none_or(|name| name.trim().is_empty())
        || (definition.str("GetMethod").is_none_or(|value| value.trim().is_empty())
            && definition.str("Description").is_none_or(|value| value.trim().is_empty())
            && str_list(&definition, "PreMedalIdList").is_empty())
    {
        return false;
    }
    let Some(display) = definition.i64("DisplayTime") else { return false };
    let group_date = public.group_dates.get(id).copied().unwrap_or(0);
    if display > now || group_date > now { return false; }
    if category != "activityMedal" { return true; }
    if let Some(published) = historical_event_status(package, id, definition, public, now) {
        return published;
    }
    // 旧活动可能缺少 ActivityBasicInfo，已发布的组或已过的期限也能证明曾经公开。
    if display > 0 || group_date > 0 { return true; }
    definition.list("ExpireTimes").is_some_and(|ranges| {
        ranges.records().any(|range| {
            let Some((start, end)) = range.i64("Start").zip(range.i64("End")) else { return false };
            (0 < start && start <= now) || (0 < end && end <= now)
        })
    })
}

fn seed_public_collection(
    state: &mut PlayerState, package: &Package, ids: &[String], defs: &MedalDefs, now: i64,
) -> RuleResult {
    let mut pending: Vec<_> = ids.iter().filter_map(|id| {
        let def = package.medal(id)?;
        // 预载图鉴不能证明领奖资格，带奖励的勋章须由进度规则判定。
        if def.list("MedalRewardGroup").is_some_and(|groups| !groups.is_empty()) {
            return None;
        }
        let rule = defs.by_id(id)?;
        (rule.published_by(now) && !entry_done(state, id)
            && historically_collectible(package, id, def, &defs.groups, now)).then_some(rule)
    }).collect();
    let mut granted = Vec::new();
    loop {
        let before = granted.len();
        let mut remaining = Vec::new();
        for rule in pending {
            if !rule.pre.iter().all(|id| entry_done(state, id)) {
                remaining.push(rule);
                continue;
            }
            let value = match rule.goal(package) {
                Some(MedalGoal::Flag) => None,
                Some(MedalGoal::Count(target)) => Some((saved_progress(state, &rule.id).max(target), target)),
                None => continue,
            };
            write_medal_progress(state, now.max(1), &rule.id, value, true, &mut granted)?;
        }
        if granted.len() == before { break; }
        pending = remaining;
    }
    tracing::debug!(granted = granted.len(), "loaded published medal collection in fresh maxed template; no reward receipt");
    Ok(())
}
