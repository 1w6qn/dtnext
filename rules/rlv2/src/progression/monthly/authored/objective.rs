//! Authored monthly-team objectives over already accepted battle facts.
use dtnext_rules_core::prelude::*;
use crate::{BattleOutcome, starting_character::Member};
use std::collections::BTreeSet;

#[derive(Clone)]
enum Metric<'p> {
    Operator { base: &'p str, form: Option<&'p str> },
    Skill(&'p str),
    Summons(Vec<&'p str>),
}

pub(crate) struct Objective<'p> {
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

fn required_skill<'p>(pkg: &'p Package, unit: &Record<'p>, name: &str) -> Option<&'p str> {
    let matches = unit.records("Skills").filter_map(|row| {
        let id = row.nonempty_str("SkillId")?;
        let skill = pkg.skill(id)?;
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
    pub(in crate::progression::monthly) fn from_row(pkg: &'p Package, row: &Record<'p>) -> Option<Self> {
        let member = Member::from_month(row.list("TeamChars")?.table(0)?)?;
        let (character, actual) = member.definitions(pkg)?;
        let (base, form) = (member.id, member.template);
        let subject = character.nonempty_str("Name")?;
        let text = row.nonempty_str("TaskDes")?.trim();
        let (goal, metric) = if let Some(text) = text.strip_prefix("累计开启") {
            let (goal, tail) = quantity(text)?;
            let name = tail.strip_prefix("次")?.strip_prefix(subject)?.strip_prefix("的")?;
            (goal, Metric::Skill(required_skill(pkg, &actual, name)?))
        } else if let Some(text) = text.strip_prefix("累计使用") {
            let (goal, tail) = quantity(text)?;
            if tail.strip_prefix("个")?.strip_suffix("的召唤物")? != subject { return None; }
            let tokens = authored_tokens(&actual).into_iter().collect::<Vec<_>>();
            if tokens.is_empty() { return None; }
            (goal, Metric::Summons(tokens))
        } else {
            let (goal, tail) = quantity(text.strip_prefix("累计部署")?)?;
            let name = tail.strip_prefix("次")?;
            if name == subject || actual.nonempty_str("Name") == Some(name) {
                (goal, Metric::Operator { base, form })
            } else {
                let candidates = authored_tokens(&actual);
                let tokens = if name.strip_suffix("的战术点") == Some(subject) {
                    candidates.into_iter().collect::<Vec<_>>()
                } else {
                    candidates.into_iter().filter(|id| {
                        pkg.character(id)
                            .and_then(|row| row.nonempty_str("Name")) == Some(name)
                    }).collect()
                };
                if tokens.len() != 1 { return None; }
                (goal, Metric::Summons(tokens))
            }
        };
        Some(Self { goal, metric })
    }

    pub(crate) fn for_battle(&self, outcome: &BattleOutcome) -> i64 {
        let deployed = |id: &str| outcome.deployments.get(id).copied().unwrap_or(0).max(0);
        match &self.metric {
            Metric::Operator { base, form } => {
                // Older reports name a form by its base char; a payload
                // with both aliases never counts the same deployment twice.
                deployed(base).max(form.map_or(0, deployed))
            }
            Metric::Skill(id) => outcome.skill_triggers.get(*id).copied().unwrap_or(0).max(0),
            Metric::Summons(tokens) => tokens.iter().map(|id| deployed(id)).fold(0, i64::saturating_add),
        }
    }
}

pub(crate) fn month_objective<'p>(
    pkg: &'p Package, detail: &Record<'p>, theme: &str, id: &str, started: i64,
) -> Option<Objective<'p>> {
    let row = crate::monthly::month_squad(detail, id)?;
    if !crate::monthly::month_available(pkg, theme, &row, started) { return None; }
    Objective::from_row(pkg, &row)
}
