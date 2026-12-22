//! Authored monthly-team objectives over already accepted battle facts.
use dtnext_rules_core::prelude::*;
use crate::rlv2::BattleOutcome;
use std::collections::BTreeSet;

#[derive(Clone)]
enum Metric<'p> {
    Operator { base: &'p str, form: Option<&'p str> },
    Skill(&'p str),
    Summons { owner: &'p str, tokens: Vec<&'p str> },
}

pub(in crate::rlv2) struct Objective<'p> {
    pub goal: i64,
    metric: Metric<'p>,
}

fn quoted(value: &str) -> &str {
    value.trim().trim_matches(['“', '”', '"']).trim()
}

fn quantity(text: &str) -> Option<(i64, &str)> {
    let end = text.bytes().take_while(u8::is_ascii_digit).count();
    let amount = text[..end].parse::<i64>().ok().filter(|n| *n > 0)?;
    Some((amount, &text[end..]))
}

fn character_record<'p>(pkg: &'p Package, id: &str) -> Option<Record<'p>> {
    pkg.record("character_table", "Characters", id)
}

fn required_skill<'p>(pkg: &'p Package, unit: &Record<'p>, name: &str) -> Option<&'p str> {
    let matches = unit.records("Skills").filter_map(|row| {
        let id = row.nonempty_str("SkillId")?;
        let skill = pkg.record("skill_table", "Skills", id)?;
        (skill.nonempty_str("SkillId") == Some(id) && skill.records("Levels")
            .any(|level| level.nonempty_str("Name").is_some_and(|label| quoted(label) == quoted(name))))
            .then_some(id)
    }).collect::<BTreeSet<_>>();
    (matches.len() == 1).then(|| matches.into_iter().next()).flatten()
}

fn authored_tokens<'p>(unit: &Record<'p>) -> BTreeSet<&'p str> {
    unit.records("DisplayTokenDict").filter_map(|row| {
        if row.bool("Value") != Some(true) { return None; }
        row.nonempty_str("Key")
    }).collect()
}

impl<'p> Objective<'p> {
    fn from_row(pkg: &'p Package, row: &Record<'p>) -> Option<Self> {
        let member = row.list("TeamChars")?.table(0)?;
        let base = member.nonempty_str("TeamCharId")?;
        let form = member.nonempty_str("TeamTmplId");
        let character = character_record(pkg, base)?;
        let form_row = form.and_then(|id| character_record(pkg, id));
        let subject = character.nonempty_str("Name")?;
        let actual = form_row.as_ref().unwrap_or(&character);
        let text = row.nonempty_str("TaskDes")?.trim();
        let (goal, metric) = if let Some(text) = text.strip_prefix("累计开启") {
            let (goal, tail) = quantity(text)?;
            let name = tail.strip_prefix("次")?.strip_prefix(subject)?.strip_prefix("的")?;
            (goal, Metric::Skill(required_skill(pkg, actual, name)?))
        } else if let Some(text) = text.strip_prefix("累计使用") {
            let (goal, tail) = quantity(text)?;
            if tail.strip_prefix("个")?.strip_suffix("的召唤物")? != subject { return None; }
            let tokens = authored_tokens(actual).into_iter().collect::<Vec<_>>();
            if tokens.is_empty() { return None; }
            (goal, Metric::Summons { owner: base, tokens })
        } else {
            let (goal, tail) = quantity(text.strip_prefix("累计部署")?)?;
            let name = tail.strip_prefix("次")?;
            if name == subject || actual.nonempty_str("Name") == Some(name) {
                (goal, Metric::Operator { base, form })
            } else {
                let candidates = authored_tokens(actual);
                let tokens = if name.strip_suffix("的战术点") == Some(subject) {
                    candidates.into_iter().collect::<Vec<_>>()
                } else {
                    candidates.into_iter().filter(|id| {
                        character_record(pkg, id)
                            .and_then(|row| row.nonempty_str("Name")) == Some(name)
                    }).collect()
                };
                if tokens.len() != 1 { return None; }
                (goal, Metric::Summons { owner: base, tokens })
            }
        };
        Some(Self { goal, metric })
    }

    pub(in crate::rlv2) fn for_battle(&self, outcome: &BattleOutcome) -> i64 {
        let deployed = |id: &str| outcome.deployments.get(id).copied().unwrap_or(0).max(0);
        match &self.metric {
            Metric::Operator { base, form } => {
                // Older reports name a form by its base char; a payload
                // with both aliases never counts the same deployment twice.
                deployed(base).max(form.map_or(0, deployed))
            }
            Metric::Skill(id) => outcome.skill_triggers.get(*id).copied().unwrap_or(0).max(0),
            Metric::Summons { tokens, .. } => tokens.iter().map(|id| deployed(id)).fold(0, i64::saturating_add),
        }
    }

    pub(super) fn run_progress(&self, state: &mut PlayerState) -> i64 {
        let read = |state: &mut PlayerState, branch, id| {
            crate::ext::ext_get_i64(state, &["rlv2", "run", branch, id]).unwrap_or(0).max(0)
        };
        match &self.metric {
            Metric::Operator { base, form } => {
                let direct = read(state, "charDeployments", base);
                direct.max(form.map_or(0, |id| read(state, "charDeployments", id)))
            }
            Metric::Skill(id) => read(state, "skillTriggers", id),
            Metric::Summons { owner, tokens } => {
                let exact = tokens.iter().map(|token| read(state, "charDeployments", token))
                    .fold(0i64, i64::saturating_add);
                // Reuse the typed legacy per-owner summon record, not a second
                // sum of the same reports, when resuming an already ongoing run.
                exact.max(read(state, "summonDeployments", owner))
            }
        }
    }
}

pub(in crate::rlv2) fn month_objective<'p>(
    pkg: &'p Package, detail: &Record<'p>, theme: &str, id: &str, started: i64,
) -> Option<Objective<'p>> {
    let row = super::month_squad(detail, id)?;
    if !super::month_available(pkg, theme, &row, started) { return None; }
    Objective::from_row(pkg, &row)
}
