use super::{Catalog, Stage, presets::Presets};
use dtnext_data::{Record, record::key_values};
use std::collections::BTreeSet;

pub(super) fn resolve(
    stage: &mut Stage,
    c: &Catalog,
    row: Record<'_>,
    buf: &[u8],
    preset: &Presets<'_>,
    topic: &str,
) {
    let gap = "conditional_branches_not_simulated";
    if stage.warnings.contains(gap) && inactive(stage, c, row, buf, preset, topic).is_some() {
        stage.warnings.remove(gap);
        stage
            .warnings
            .insert("rogue_bad_box_branches_inactive_trial".into());
    }
}

// 只排除本次排程没有选中的箱子。无法完整绑定时保留原分支缺口。
fn inactive(
    stage: &Stage,
    c: &Catalog,
    row: Record<'_>,
    buf: &[u8],
    preset: &Presets<'_>,
    topic: &str,
) -> Option<()> {
    let context = &stage.identity.context;
    if context.rogue_battle.as_ref().is_some_and(|battle| {
        battle.chest_cnt != 0
            || battle.gold_trap_cnt != 0
            || battle.box_info.values().any(|&n| n != 0)
    }) || stage
        .warnings
        .contains("shared_or_unanchored_random_pack_unverified")
    {
        return None;
    }
    let constants = c.pkg.rogue_detail(topic)?.table("GameConst")?;
    let bad = constants.nonempty_str("BadBoxTrapId")?;
    let ids: BTreeSet<_> = [
        "BadBoxTrapId",
        "NormBoxTrapId",
        "RareBoxTrapId",
        "ToolBoxTrapId",
    ]
    .into_iter()
    .filter_map(|name| constants.nonempty_str(name))
    .collect();
    let mut aliases = BTreeSet::new();
    let mut sources = BTreeSet::new();
    let mut branches = BTreeSet::new();
    for p in &preset.token_insts {
        if !ids.contains(p.id.as_str()) {
            continue;
        }
        let alias = p.alias.as_deref()?;
        if !p.hidden
            || p.scheduled
            || !aliases.insert(alias)
            || p.raw["inst"]["characterKey"].as_str() != Some(p.id.as_str())
        {
            return None;
        }
        if p.id != bad {
            continue;
        }
        // branch_id 与 Alias 并不总是相同。例如有些主题使用 mbx1 或 branch_1。
        let [pair] = p.raw["overrideSkillBlackboard"].as_array()?.as_slice() else {
            return None;
        };
        let name = pair["valueStr"].as_str()?;
        if !p.gaps.is_empty()
            || p.skill_id.is_none()
            || pair["key"] != "branch_id"
            || name.is_empty()
            || !branches.insert(name)
            || p.raw["overrideTalents"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
        {
            return None;
        }
        sources.insert(alias);
    }
    if branches.is_empty() || branches.len() != row.list("Branches")?.len() {
        return None;
    }
    let mut pending = branches.clone();
    for (name, branch) in key_values(row.list("Branches")) {
        if !pending.remove(name) {
            return None;
        }
        let mut actions = branch
            .records("Phases")
            .flat_map(|phase| phase.records("Actions"));
        let action = actions.next()?;
        let flags = c.layout.flags(buf, action).ok()?;
        if actions.next().is_some()
            || action.i64("ActionType")? != 0
            || action.i64("Count")? != 1
            || !action.bool("ManagedByScheduler")?
            || action.nonempty_str("Key").is_none()
            || flags.random
            || flags.hidden.is_some()
        {
            return None;
        }
    }
    if !pending.is_empty() {
        return None;
    }
    let related = |key: &str| aliases.contains(key) || branches.contains(key) || ids.contains(key);
    if stage
        .rules
        .replace
        .iter()
        .any(|(from, to)| related(from) || related(to))
        || stage
            .waves
            .iter()
            .flat_map(|w| &w.actions)
            .filter_map(|a| a.script_key.as_deref())
            .any(related)
    {
        return None;
    }
    // 每个恶箱必须只有一个受随机组控制的激活入口，不能经普通动作直接触发。
    let mut unbound = sources.clone();
    for action in row
        .records("Waves")
        .flat_map(|w| w.records("Fragments"))
        .flat_map(|f| f.records("Actions"))
    {
        let Some(key) = action.nonempty_str("Key") else {
            continue;
        };
        if sources.contains(key) {
            let flags = c.layout.flags(buf, action).ok()?;
            if !unbound.remove(key)
                || action.i64("ActionType")? != 6
                || action.i64("Count")? != 1
                || !action.bool("ManagedByScheduler")?
                || flags.group.is_none()
                || flags.pack.is_some()
                || flags.hidden.is_some()
            {
                return None;
            }
        } else if branches.contains(key) || ids.contains(key) {
            return None;
        }
    }
    if !unbound.is_empty() {
        return None;
    }
    let reference = |key: &str, text: Option<&str>| {
        key.contains("branch") || related(key) || text.is_some_and(related)
    };
    let refers =
        |p: Record<'_>| reference(p.str("Key").unwrap_or_default(), p.nonempty_str("ValueStr"));
    if context.conditions.iter().flat_map(|v| &v.runes).any(|r| {
        related(&r.key)
            || r.blackboard
                .iter()
                .any(|p| reference(&p.key, p.value_str.as_deref()))
    }) {
        return None;
    }
    for p in preset
        .character_cards
        .iter()
        .chain(&preset.character_insts)
        .chain(&preset.token_cards)
        .chain(preset.token_insts.iter().filter(|p| p.id != bad))
    {
        if branches.contains(p.key())
            || sources.contains(p.key())
            || (ids.contains(p.id.as_str()) && p.position.is_none())
            || (aliases.contains(p.key()) && !ids.contains(p.id.as_str()))
            || p.raw["overrideSkillBlackboard"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(
                    p.raw["overrideTalents"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .flat_map(|t| t["blackboard"].as_array().into_iter().flatten()),
                )
                .any(|v| {
                    reference(
                        v["key"].as_str().unwrap_or_default(),
                        v["valueStr"].as_str(),
                    )
                })
        {
            return None;
        }
        // 装置可以只在技能表或天赋中提供 branch_id，关卡内不另设覆盖值。
        let definition = c.pkg.character_or_patch(&p.id)?;
        if definition
            .records("Talents")
            .chain(definition.table("Trait"))
            .flat_map(|bundle| bundle.records("Candidates"))
            .flat_map(|t| t.records("Blackboard"))
            .any(refers)
        {
            return None;
        }
        for id in p.skill_id.iter().chain(&p.unresolved_skill_ids) {
            if c.pkg
                .skill(id)?
                .records("Levels")
                .flat_map(|s| s.records("Blackboard"))
                .any(refers)
            {
                return None;
            }
        }
    }
    if row
        .records("Runes")
        .chain(row.records("GlobalBuffs"))
        .chain(
            row.records("OptionalRunes")
                .flat_map(|g| g.records("Value")),
        )
        .flat_map(|r| r.records("Blackboard"))
        .any(refers)
    {
        return None;
    }
    let enemy_source = |r: Record<'_>| {
        r.records("TalentBlackboard")
            .chain(r.records("Skills").flat_map(|s| s.records("Blackboard")))
            .any(refers)
    };
    if row
        .records("Enemies")
        .chain(
            row.records("EnemyDbRefs")
                .filter_map(|r| r.table("OverwrittenData")),
        )
        .any(enemy_source)
    {
        return None;
    }
    for enemy in &stage.enemies {
        if let Some(records) = c.pkg.list("enemy_database", "Enemies", &enemy.id)
            && records
                .records()
                .filter_map(|r| r.table("EnemyData"))
                .any(enemy_source)
        {
            return None;
        }
    }
    Some(())
}
