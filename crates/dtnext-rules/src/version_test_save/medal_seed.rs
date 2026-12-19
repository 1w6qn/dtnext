use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::{Package, Record};
use dtnext_rules_core::{
    activity::window::ActivityPeriod,
    medal::{MEDAL_CONTAINER, MEDAL_TABLE},
    reward::ITEM_TYPE_ENUM,
    str_list,
    tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE},
};
use dtnext_state::PlayerState;

use crate::{medal::reward_medal_v2, medal_progress::refresh_medals, RuleError};

type ActivityLinks = BTreeMap<String, BTreeSet<String>>;

/// Read the package's explicit medal-group → activity links. An activity medal
/// without a provable open edition is not pre-awarded by the template.
fn activity_links(package: &Package) -> ActivityLinks {
    let Some(types) = package
        .root_record(MEDAL_TABLE, "clz_Torappu_MedalData")
        .and_then(|root| root.list("MedalTypeData"))
    else {
        return BTreeMap::new();
    };
    let mut links = BTreeMap::<String, BTreeSet<String>>::new();
    for ty in (0..types.len()).filter_map(|i| types.table(i)).filter_map(|row| row.table("Value")) {
        let Some(groups) = ty.list("GroupData") else { continue };
        for group in (0..groups.len()).filter_map(|i| groups.table(i)) {
            let activity_ids = str_list(&group, "LinkedActIds");
            for medal in str_list(&group, "MedalId") {
                links.entry(medal).or_default().extend(activity_ids.iter().cloned());
            }
        }
    }
    links
}

fn visible_and_available(
    package: &Package,
    id: &str,
    definition: Record<'_>,
    links: &ActivityLinks,
    now: i64,
) -> bool {
    if definition.i64("DisplayTime").is_some_and(|ts| ts > now) {
        return false;
    }
    if definition.str("MedalType") == Some("activityMedal") {
        let ids = links.get(id);
        let linked = ids.into_iter().flatten().any(|activity| {
            ActivityPeriod::Play.is_open_with_positive_start(package, activity, now)
        });
        if linked || ids.is_some_and(|ids| !ids.is_empty()) {
            return linked;
        }
        // Old layouts may not carry links. Accept only an explicit activity
        // parameter which exists as a real active edition, never a guessed id.
        return str_list(&definition, "UnlockParam").first().is_some_and(|activity| {
            package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity).is_some()
                && ActivityPeriod::Play.is_open_with_positive_start(package, activity, now)
        });
    }
    if let Some(ranges) = definition.list("ExpireTimes").filter(|ranges| ranges.len() > 0) {
        return (0..ranges.len()).filter_map(|i| ranges.table(i)).any(|range| {
            let start = range.i64("Start").unwrap_or(0);
            let end = range.i64("End").unwrap_or(0);
            (start <= 0 || start <= now) && (end <= 0 || now <= end)
                && (start > 0 || end > 0)
        });
    }
    true
}

fn sole_safe_reward_group(package: &Package, definition: Record<'_>) -> Option<String> {
    let groups = definition.list("MedalRewardGroup")?;
    if groups.len() != 1 { return None; }
    let group = groups.table(0)?;
    let id = group.str("GroupId").filter(|id| !id.is_empty())?;
    let items = group.list("ItemList")?;
    if items.len() == 0 { return None; }
    for i in 0..items.len() {
        let item = items.table(i)?;
        item.str("Id").filter(|item_id| !item_id.is_empty())?;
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
) -> Result<(), RuleError> {
    use dtnext_rules_core::tables::{GACHA_CLASS, GACHA_TABLE};
    use dtnext_state::WalletCurrency;

    let count = target.saturating_sub(first_count);
    if count <= 0
        || state.wallet_balance(WalletCurrency::RecruitLicense) < count
        || state.wallet_balance(WalletCurrency::InstantFinishTicket) < count
    {
        return Ok(());
    }
    const SEED: u64 = 0x4454_4E45_5854_0001;
    let Some(pool) = package.root_record(GACHA_TABLE, GACHA_CLASS)
        .and_then(|root| root.table("RecruitPool")) else { return Ok(()); };
    let max_minutes = pool.table("RecruitConstants")
        .and_then(|rules| rules.i64("MaxRecruitTime")).unwrap_or(0);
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
        crate::normal_gacha(state, package, now, slot, &[], duration, nonce, None)?;
        crate::boost_normal_gacha(state, Some(package), now, slot)?;
        crate::finish_normal_gacha(state, package, now, slot, nonce.rotate_left(11), None)?;
    }
    Ok(())
}

fn complete_reward_bearing_recruitment_medals(
    state: &mut PlayerState,
    package: &Package,
    ids: &[String],
    links: &ActivityLinks,
    now: i64,
) -> Result<(), RuleError> {
    use dtnext_rules_core::medal::counter_value;

    // Bound template generation even if a future release raises its targets.
    const MAX_TEMPLATE_RECRUITMENTS: i64 = 1_000;
    let target = ids.iter().filter_map(|id| {
        let def = package.record(MEDAL_TABLE, MEDAL_CONTAINER, id)?;
        if def.str("Template") != Some("RecruitCount")
            || !visible_and_available(package, id, def, links, now)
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

/// Run the existing medal evaluator against real, already generated template
/// state. Import only proven medal rows, not its counters, pending push items,
/// or other data. No battle/receipt simulation or front-door runtime identity.
pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let Some(ids) = package.keys(MEDAL_TABLE, MEDAL_CONTAINER) else { return Ok(()); };
    let links = activity_links(package);
    let mut draft = state.fork();
    complete_reward_bearing_recruitment_medals(&mut draft, package, &ids, &links, now)?;
    // Completion and a reward may affect predicates for another medal. The
    // universe is finite; only merges of new medal ids or receipts continue.
    loop {
        let mut evaluation = draft.fork();
        refresh_medals(&mut evaluation, package, now)?;
        let mut changed = false;
        // Resolve collection dependencies within this evaluator result; a
        // fresh pass would no longer see already accepted children as new.
        loop {
            let mut added = false;
            for id in &ids {
                let path = ["medal", "medals", id];
                let Some(def) = package.record(MEDAL_TABLE, MEDAL_CONTAINER, id) else { continue };
                if !visible_and_available(package, id, def, &links, now)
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
            let Some(def) = package.record(MEDAL_TABLE, MEDAL_CONTAINER, id) else { continue };
            if !visible_and_available(package, id, def, &links, now)
                || draft.get_i64(&["medal", "medals", id, "fts"]).unwrap_or(0) <= 0
                || draft.get_i64(&["medal", "medals", id, "rts"]).unwrap_or(-1) != -1
            {
                continue;
            }
            if let Some(group) = sole_safe_reward_group(package, def) {
                // Production v2 validation and actual delivery are both
                // required; leave an unsupported or no-op receipt unclaimed.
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
    seed_public_collection(&mut draft, package, &ids, &links, now)?;
    *state = draft;
    Ok(())
}

#[derive(Default)]
struct PublicMedalIndex {
    categories: BTreeSet<String>,
    group_dates: BTreeMap<String, i64>,
}

/// The public collection definition differs from the currently earnable set.
/// An expired event can still have medals an older player legally displays.
fn public_medal_index(package: &Package) -> PublicMedalIndex {
    let mut index = PublicMedalIndex::default();
    let Some(types) = package
        .root_record(MEDAL_TABLE, "clz_Torappu_MedalData")
        .and_then(|root| root.list("MedalTypeData"))
    else { return index };
    for entry in (0..types.len()).filter_map(|i| types.table(i)) {
        if let Some(category) = entry.str("Key").filter(|category| !category.is_empty()) {
            index.categories.insert(category.to_owned());
        }
        let Some(groups) = entry.table("Value").and_then(|row| row.list("GroupData")) else { continue };
        for group in (0..groups.len()).filter_map(|i| groups.table(i)) {
            let Some(published) = group.i64("GroupGetTime").filter(|&time| time > 0) else { continue };
            for medal in str_list(&group, "MedalId") {
                index.group_dates.entry(medal)
                    .and_modify(|date| *date = (*date).min(published)).or_insert(published);
            }
        }
    }
    index
}

fn historical_event_status(
    package: &Package, id: &str, definition: Record<'_>, links: &ActivityLinks, now: i64,
) -> Option<bool> {
    use dtnext_rules_core::activity::window::ActivityWindow;
    let started = |activity: &str| -> Option<bool> {
        let record = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity)?;
        Some(ActivityWindow::validated(record).is_some_and(|window| window.bounds().0 <= now))
    };
    if let Some(linked) = links.get(id).filter(|activities| !activities.is_empty()) {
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
    links: &ActivityLinks,
    public: &PublicMedalIndex,
    now: i64,
) -> bool {
    let Some(category) = definition.str("MedalType").filter(|category| public.categories.contains(*category)) else {
        return false;
    };
    // Names plus an obtain/description/collection condition are sourced in
    // the native catalogue; generic internal records are not entitlements.
    if definition.str("MedalName").is_none_or(|name| name.trim().is_empty())
        || (definition.str("GetMethod").is_none_or(|value| value.trim().is_empty())
            && definition.str("Description").is_none_or(|value| value.trim().is_empty())
            && str_list(&definition, "PreMedalIdList").is_empty())
    {
        return false;
    }
    let display = definition.i64("DisplayTime").unwrap_or(0);
    let group_date = public.group_dates.get(id).copied().unwrap_or(0);
    if display > now || group_date > now { return false; }
    if category != "activityMedal" { return true; }
    if let Some(published) = historical_event_status(package, id, definition, links, now) {
        return published;
    }
    // Older event groups may have no ActivityBasicInfo row in this package.
    // A public group's release or an already elapsed native expiry window
    // still proves historic publication; unknown or exclusively future does not.
    if display > 0 || group_date > 0 { return true; }
    definition.list("ExpireTimes").is_some_and(|ranges| {
        (0..ranges.len()).filter_map(|i| ranges.table(i)).any(|range| {
            let start = range.i64("Start").unwrap_or(0);
            let end = range.i64("End").unwrap_or(0);
            (0 < start && start <= now) || (0 < end && end <= now)
        })
    })
}

fn seed_public_collection(
    state: &mut PlayerState, package: &Package, ids: &[String], links: &ActivityLinks, now: i64,
) -> Result<(), RuleError> {
    let public = public_medal_index(package);
    let mut pending: Vec<_> = ids.iter().filter_map(|id| {
        let def = package.record(MEDAL_TABLE, MEDAL_CONTAINER, id)?;
        // Preloaded catalogue ownership is not an earned claim. Reward-bearing
        // medals must come through the evaluator above, not historical preload.
        if def.list("MedalRewardGroup").is_some_and(|groups| !groups.is_empty()) {
            return None;
        }
        historically_collectible(package, id, def, links, &public, now)
            .then(|| (id, str_list(&def, "PreMedalIdList")))
    }).filter(|(id, _)| state.get_i64(&["medal", "medals", id, "fts"]).unwrap_or(0) <= 0).collect();
    let mut granted = 0;
    loop {
        let mut remaining = Vec::new();
        let mut added = false;
        for (id, pre) in pending {
            if pre.iter().any(|id| state.get_i64(&["medal", "medals", id, "fts"]).unwrap_or(0) <= 0) {
                remaining.push((id, pre));
                continue;
            }
            let path = ["medal", "medals", id];
            // fts is the ordinary collection ownership timestamp. This is the
            // template's preload time, not a historic player accomplishment.
            // Preserve any actual receipt and never create a claimed reward.
            let mut row = state.get(&path).filter(serde_json::Value::is_object)
                .unwrap_or_else(|| serde_json::json!({"id":id,"val":[],"rts":-1}));
            row["fts"] = serde_json::json!(now.max(1));
            state.set_value(&path, row)?;
            added = true;
            granted += 1;
        }
        if !added { break; }
        pending = remaining;
    }
    tracing::debug!(granted, "loaded published medal collection in fresh maxed template; no reward receipt");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE with the real CN 2.8.01 e79 data"]
    fn full_recruitment_milestones_through_standard_transactions() {
        use dtnext_state::{DungeonStageField, WalletCurrency};

        let path = std::env::var_os("DTNEXT_REGRESSION_PACKAGE").expect("real e79 package");
        let package = Package::open(path).unwrap();
        let now = 1_797_650_000;
        let mut state = PlayerState::default_minimal();
        // A legitimate main-story prerequisite in this isolated fixture,
        // without pre-seeding recruitment counters or claim receipts.
        state.set_dungeon_stage("main_00-02", DungeonStageField::State, 3).unwrap();
        state.wallet_set(WalletCurrency::Gold, 100_000_000).unwrap();
        state.wallet_set(WalletCurrency::RecruitLicense, 9_999).unwrap();
        state.wallet_set(WalletCurrency::InstantFinishTicket, 9_999).unwrap();
        let started = std::time::Instant::now();
        let ids = package.keys(MEDAL_TABLE, MEDAL_CONTAINER).unwrap();
        complete_reward_bearing_recruitment_medals(&mut state, &package, &ids, &activity_links(&package), now).unwrap();
        println!("normal recruitment transactions: 1000 in {:?}", started.elapsed());
        assert_eq!(state.get_i64(&["status", "recruitLicense"]), Some(8_999));
        assert_eq!(state.get_i64(&["status", "instantFinishTicket"]), Some(8_999));
        // This e79 one-hour, no-tag format has a native zero gold fee.
        assert_eq!(state.wallet_balance(WalletCurrency::Gold), 100_000_000);
        seed(&mut state, &package, now).unwrap();
        assert_eq!(state.get_i64(&["status", "recruitLicense"]), Some(8_999));
        for id in ["medal_player_recruitcount_03", "medal_player_recruitcount_05"] {
            assert_eq!(state.get_i64(&["medal", "medals", id, "fts"]), Some(now));
            assert_eq!(state.get_i64(&["medal", "medals", id, "rts"]), Some(now));
            assert_eq!(state.get_str(&["medal", "medals", id, "reward"]).as_deref(), Some("default"));
            assert!(reward_medal_v2(&mut state, &package, now, id, "default").unwrap().items.is_empty());
        }
        let id = "voucher_recruitR5_pick2";
        let total: i64 = state.object_keys(&["consumable", id]).unwrap().into_iter().map(|instance| {
            assert!(instance.parse::<i32>().unwrap() > 0);
            assert_eq!(state.get_i64(&["consumable", id, &instance, "ts"]), Some(-1));
            state.get_i64(&["consumable", id, &instance, "count"]).unwrap()
        }).sum();
        assert_eq!(total, 2);
    }
}
