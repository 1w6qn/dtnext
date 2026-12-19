//! Persistent SandBox progress that can be initialized without an active run.

use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::{Package, Record};
use dtnext_rules_core::{reward::RewardBundle, tables::SANDBOX_TABLE};
use dtnext_state::PlayerState;
use serde_json::json;

use crate::{RuleError, sandbox_v2, sandbox_v3};

const ROOT: &str = "sandboxPerm";
const V2: &str = "SANDBOX_V2";
const V3: &str = "SANDBOX_V3";

pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let Some(root) = package.root_record(SANDBOX_TABLE, "clz_Torappu_SandboxPermTable") else {
        return Ok(());
    };
    let Some(detail) = root.table("Detail") else {
        return Ok(());
    };
    let is_open = |id: &str| {
        root.dict_record("BasicInfo", id)
            .and_then(|row| row.i64("TopicStartTime"))
            .is_some_and(|start| start > 0 && start <= now)
    };
    let mut draft = state.fork();
    let original_topic = draft.get(&[ROOT, "topic"]);
    if let Some(content) = sandbox_v2::Content::load(package).map_err(rule)? {
        for (topic, topic_data) in
            entries(detail, "SandboxV2TemplateData").filter(|(topic, _)| is_open(topic))
        {
            let path = [ROOT, "template", V2, topic];
            if draft.get(&path).is_some_and(|save| !save.is_null()) {
                continue;
            }
            sandbox_v2::apply(
                &mut draft,
                package,
                &content,
                None,
                "",
                now,
                sandbox_v2::Action::ChangeTopic,
                &json!({"topicId":topic}),
            )
            .map_err(rule)?;
            // V2 purchases belong to an expedition. Its real exit refunds them,
            // so the legal outside-run starter state is points, not purchased nodes.
            let ceiling = topic_data
                .records("BaseUpdate")
                .filter_map(|row| row.i64("BaseLevel"))
                .max()
                .unwrap_or(0);
            let (cost, _) = technology_plan(topic_data, ceiling)?;
            seed_technology_tokens(&mut draft, V2, topic, cost)?;
        }
    }
    if let Some(content) = sandbox_v3::Content::load(package).map_err(rule)? {
        for (topic, topic_data) in entries(detail, "SandboxV3TemplateData")
            .filter(|(topic, _)| is_open(topic) && content.contains(topic))
        {
            let path = [ROOT, "template", V3, topic];
            if draft.get(&path).is_some_and(|save| !save.is_null()) {
                continue;
            }
            sandbox_v3::select_topic(&mut draft, &content, topic, false).map_err(rule)?;
            let level = seed_v3_base(&mut draft, package, &content, topic, topic_data, now)?;
            let recipes: BTreeSet<_> = entries(topic_data, "CookbookData")
                .map(|(id, _)| id)
                .filter(|id| !id.is_empty())
                .collect();
            if !recipes.is_empty() {
                draft.set_value(
                    &[ROOT, "template", V3, topic, "inventory", "cookbook"],
                    json!(recipes),
                )?;
            }
            let (cost, order) = technology_plan(topic_data, level)?;
            seed_technology_tokens(&mut draft, V3, topic, cost)?;
            for tech in order {
                sandbox_v3::apply(
                    &mut draft,
                    package,
                    &content,
                    None,
                    "",
                    now,
                    sandbox_v3::Action::UnlockTech,
                    &json!({"topicId":topic,"techId":tech}),
                )
                .map_err(rule)?;
            }
            sandbox_v3::apply(
                &mut draft,
                package,
                &content,
                None,
                "",
                now,
                sandbox_v3::Action::HomeEnter,
                &json!({"topicId":topic}),
            )
            .map_err(rule)?;
        }
    }
    if let Some(topic) = original_topic {
        draft.set_value(&[ROOT, "topic"], topic)?;
    } else {
        draft.remove_value(&[ROOT, "topic"])?;
    }
    *state = draft;
    Ok(())
}

fn seed_v3_base(
    state: &mut PlayerState,
    package: &Package,
    content: &sandbox_v3::Content,
    topic: &str,
    data: Record<'_>,
    now: i64,
) -> Result<i64, RuleError> {
    let level_path = [ROOT, "template", V3, topic, "base", "level"];
    let mut level = state.get_i64(&level_path).unwrap_or(1);
    let Some(gold) = data
        .table("GameConst")
        .and_then(|v| v.str("BasementGoldItemId"))
    else {
        return Ok(level);
    };
    let levels: BTreeMap<_, _> = data
        .records("BasementUpdateDatas")
        .filter_map(|row| Some((row.i64("BaseLevel")?, row)))
        .collect();
    while let Some(row) = levels.get(&(level + 1)) {
        if row.records("Conditions").next().is_some() {
            break;
        }
        let costs: Vec<_> = row
            .records("Items")
            .map(|entry| {
                entry
                    .str("Key")
                    .zip(entry.i64("Value"))
                    .ok_or_else(|| RuleError::internal("Invalid SandBox base cost"))
            })
            .collect::<Result<_, _>>()?;
        // Only fund the ordinary base coin, not rare or battle-derived currency.
        if costs.iter().any(|(id, cost)| *id != gold || *cost < 0) {
            break;
        }
        for (id, cost) in costs {
            let path = [ROOT, "template", V3, topic, "inventory", "coin", id];
            if state.get_i64(&path).unwrap_or(0) < cost {
                state.set_i64(&path, cost)?;
            }
        }
        sandbox_v3::apply(
            state,
            package,
            content,
            None,
            "",
            now,
            sandbox_v3::Action::HomeUpgrade,
            &json!({"topicId":topic}),
        )
        .map_err(rule)?;
        let next = state.get_i64(&level_path).unwrap_or(0);
        if next != level + 1 {
            return Err(RuleError::internal("SandBox base upgrade did not advance"));
        }
        level = next;
    }
    // The remaining levels are the initial permanent base entitlement of
    // this template, not world wins. The actual map and quests stay untouched.
    let mut wonders = BTreeSet::new();
    for (_, row) in levels.range(..=level) {
        if let Some(id) = row.str("WonderId").filter(|id| !id.is_empty()) {
            wonders.insert(id);
        }
    }
    while let Some(row) = levels.get(&(level + 1)) {
        if let Some(id) = row.str("WonderId").filter(|id| !id.is_empty()) {
            wonders.insert(id);
        }
        if let Some(rewards) = row.list("Rewards") {
            let rewards = RewardBundle::try_from_list(package, rewards).map_err(|err| {
                RuleError::internal(format!("Invalid SandBox base reward: {err:?}"))
            })?;
            for reward in rewards {
                dtnext_rules_core::item::grant(
                    state,
                    Some(package),
                    now,
                    &reward.id,
                    &reward.item_type,
                    reward.count,
                )?;
            }
        }
        level += 1;
    }
    state.set_i64(&level_path, level)?;
    state.set_value(
        &[ROOT, "template", V3, topic, "base", "wonder"],
        json!(wonders),
    )?;
    Ok(level)
}

fn entries<'a>(record: Record<'a>, name: &str) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    record
        .records(name)
        .filter_map(|row| Some((row.str("Key")?, row.table("Value")?)))
}

fn technology_plan(data: Record<'_>, level: i64) -> Result<(i64, Vec<&str>), RuleError> {
    let rows: BTreeMap<_, _> = entries(data, "DevelopmentData")
        .filter(|(_, row)| row.i64("LimitBaseLevel").unwrap_or(0) <= level)
        .collect();
    let mut unlocked = BTreeSet::new();
    let mut cost = 0_i64;
    let mut order = Vec::new();
    loop {
        let before = unlocked.len();
        for (id, row) in &rows {
            if unlocked.contains(id)
                || row
                    .str("FrontNodeId")
                    .is_some_and(|front| !front.is_empty() && !unlocked.contains(front))
            {
                continue;
            }
            let price = row.i64("TokenCost").unwrap_or(0);
            if price < 0 || row.str("TechId") != Some(*id) {
                return Err(RuleError::internal("Invalid SandBox technology row"));
            }
            cost = cost
                .checked_add(price)
                .ok_or_else(|| RuleError::internal("SandBox technology cost overflow"))?;
            unlocked.insert(*id);
            order.push(*id);
        }
        if unlocked.len() == before {
            break;
        }
    }
    Ok((cost, order))
}

fn seed_technology_tokens(
    state: &mut PlayerState,
    kind: &str,
    topic: &str,
    cost: i64,
) -> Result<(), RuleError> {
    let path = [ROOT, "template", kind, topic, "tech", "token"];
    if state.get_i64(&path).unwrap_or(0) < cost {
        state.set_i64(&path, cost)?;
    }
    Ok(())
}

fn rule(error: anyhow::Error) -> RuleError {
    RuleError::internal(format!("SandBox template initialization: {error:#}"))
}
