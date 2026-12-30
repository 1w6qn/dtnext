use super::{Catalog, Entry, Observed, Schedule, Spawns};
use crate::{
    Stage,
    variants::{Card, Deck, Group, MAX_CASES, Pack},
};
use anyhow::{Context, Result, ensure};
use dtnext_plan_stream::Budget;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn add_counts(base: &mut Spawns, counts: &Spawns) -> Result<()> {
    for (id, n) in counts {
        let value = base.entry(id.clone()).or_default();
        *value = value.checked_add(*n).context("spawn_count_overflow")?;
    }
    Ok(())
}

fn card_counts<'a>(stage: &Stage, cards: impl Iterator<Item = &'a Card>) -> Result<Spawns> {
    let mut counts = Spawns::new();
    for card in cards {
        if card.kind != "spawn" {
            continue;
        }
        let key = stage.rules.replace.get(&card.key).unwrap_or(&card.key);
        ensure!(card.count > 0, "invalid_spawn_count");
        let n = counts.entry(key.clone()).or_default();
        *n = n
            .checked_add(card.count as u64)
            .context("spawn_count_overflow")?;
    }
    Ok(counts)
}

// 共享包会让组间计数相关。先在片段内完成删包，再和其余独立片段组合。
fn tied_counts(
    stage: &Stage,
    groups: &[Group],
    packs: &[&Pack],
    b: &Budget,
) -> Result<(Spawns, BTreeSet<Spawns>)> {
    let mut cases = vec![(true, BTreeSet::new())];
    for g in groups {
        let draw = stage
            .draws
            .iter()
            .find(|draw| (g.wave, g.fragment, &g.key) == (draw.wave, draw.fragment, &draw.group))
            .context("unbound_shared_group")?;
        let mut next = Vec::new();
        for choice in g.options.iter().filter(|o| o.weight > 0) {
            ensure!(
                cases.len() + next.len() <= MAX_CASES as usize,
                "shared_pack_case_limit"
            );
            for (matched, mask) in &cases {
                ensure!(!b.should_stop(), "interrupted");
                let mut active = mask.clone();
                active.extend(choice.cards().map(|card| (g.wave, g.fragment, card.action)));
                next.push((
                    *matched && draw.action == Some(choice.source.action),
                    active,
                ));
            }
        }
        cases = next;
    }
    let mut selected = None;
    let mut variants = BTreeSet::new();
    for (matched, mut mask) in cases {
        for pack in packs {
            pack.apply(&mut mask);
        }
        let cards = groups
            .iter()
            .flat_map(|g| g.options.iter().flat_map(|c| c.cards()))
            .chain(packs.iter().flat_map(|p| &p.members))
            .filter(|card| mask.contains(&(groups[0].wave, groups[0].fragment, card.action)));
        let counts = card_counts(stage, cards)?;
        if matched {
            selected = Some(counts.clone());
        }
        variants.insert(counts);
    }
    Ok((selected.context("missing_shared_selection")?, variants))
}

fn subtract(fixed: &mut Spawns, counts: &Spawns) -> Result<()> {
    for (id, n) in counts {
        let m = fixed.get_mut(id).context("missing_selected_spawn")?;
        *m = m.checked_sub(*n).context("unbound_selected_spawn")?;
    }
    Ok(())
}

fn covers(plan: &Spawns, seen: &Spawns) -> bool {
    seen.iter()
        .all(|(id, n)| plan.get(id).is_some_and(|m| m >= n))
}

#[derive(PartialEq, Serialize)]
pub(super) struct Envelope {
    #[serde(skip)]
    maximum: Spawns,
    groups: usize,
    distinct_count_vectors: Option<usize>,
    can_cover_observed: Option<bool>,
    can_equal_observed: Option<bool>,
    can_equal_without_summons: Option<bool>,
}

impl Envelope {
    pub fn load(
        c: &Catalog,
        entry: &Entry,
        stage: &Stage,
        selected: &Spawns,
        obs: &Observed,
        b: &Budget,
    ) -> Result<Self> {
        let mut fixed = selected.clone();
        let mut alternatives = Vec::new();
        let mut group_count = 0;
        if !stage.draws.is_empty() {
            let (row, bytes, _) = c.root(entry)?;
            let deck = Deck::weighted(c, row, bytes, &stage.rules, b)?;
            for groups in deck
                .groups
                .chunk_by(|a, b| (a.wave, a.fragment) == (b.wave, b.fragment))
            {
                let first = &groups[0];
                let packs = deck
                    .shared_packs
                    .iter()
                    .filter(|p| {
                        !p.anchors.is_empty()
                            && (p.wave, p.fragment) == (first.wave, first.fragment)
                    })
                    .collect::<Vec<_>>();
                if !packs.is_empty() {
                    let (chosen, options) = tied_counts(stage, groups, &packs, b)?;
                    subtract(&mut fixed, &chosen)?;
                    alternatives.push(options);
                    group_count += groups.len();
                    continue;
                }
                for group in groups {
                    if !group
                        .options
                        .iter()
                        .any(|item| item.cards().any(|c| c.kind == "spawn"))
                    {
                        continue;
                    }
                    let draw = stage
                        .draws
                        .iter()
                        .find(|draw| {
                            (group.wave, group.fragment, &group.key)
                                == (draw.wave, draw.fragment, &draw.group)
                        })
                        .context("unbound_spawn_group")?;
                    let mut choices = BTreeSet::new();
                    let mut found = false;
                    for option in group.options.iter().filter(|o| o.weight > 0) {
                        let counts = card_counts(stage, option.cards())?;
                        if Some(option.source.action) == draw.action {
                            found = true;
                            subtract(&mut fixed, &counts)?;
                        }
                        choices.insert(counts);
                    }
                    ensure!(found, "missing_selected_choice");
                    alternatives.push(choices);
                    group_count += 1;
                }
            }
            fixed.retain(|_, n| *n > 0);
        }
        let mut maximum = fixed.clone();
        let mut states = Some(BTreeSet::from([fixed]));
        for choices in &alternatives {
            let mut limits = Spawns::new();
            for option in choices {
                for (id, n) in option {
                    let cap = limits.entry(id.clone()).or_default();
                    *cap = (*cap).max(*n);
                }
            }
            add_counts(&mut maximum, &limits)?;
            // 超出组合预算时仍能给出各类型独立上界，不能把各自最大值当作同一分支。
            if let Some(previous) = states.take()
                && previous.len().saturating_mul(choices.len()) <= MAX_CASES as usize
            {
                let mut next = BTreeSet::new();
                for prefix in previous {
                    ensure!(!b.should_stop(), "interrupted");
                    for option in choices {
                        let mut counts = prefix.clone();
                        add_counts(&mut counts, option)?;
                        next.insert(counts);
                    }
                }
                states = Some(next);
            }
        }
        let can_equal_without_summons = obs.without_summons().and_then(|counts| {
            if covers(&maximum, &counts) {
                states.as_ref().map(|set| set.contains(&counts))
            } else {
                Some(false)
            }
        });
        let seen = &obs.spawned;
        let within_limits = covers(&maximum, seen);
        let can_cover_observed = if within_limits {
            states
                .as_ref()
                .map(|set| set.iter().any(|counts| covers(counts, seen)))
        } else {
            Some(false)
        };
        let can_equal_observed = if within_limits {
            states.as_ref().map(|set| set.contains(seen))
        } else {
            Some(false)
        };
        Ok(Self {
            maximum,
            groups: group_count,
            distinct_count_vectors: states.map(|s| s.len()),
            can_cover_observed,
            can_equal_observed,
            can_equal_without_summons,
        })
    }
}

#[derive(Default, Serialize)]
pub(super) struct Quantities {
    prefix_count_mismatches: usize,
    random_count_mismatches: usize,
    random_mismatches_with_equal_vector: usize,
    random_mismatches_unresolved: usize,
    outside_selected_schedule: usize,
    absent_enemy_extra: u64,
    repeated_enemy_extra: u64,
    summon_finish_overlap: u64,
    remaining_after_overlap: u64,
    beyond_modeled_max: u64,
    unknown_modeled_max: usize,
}

impl Quantities {
    pub fn add(&mut self, plan: &Schedule, obs: &Observed, prefix: &Spawns) -> Value {
        let different = prefix != &obs.spawned;
        self.prefix_count_mismatches += usize::from(different);
        if plan.random && different {
            self.random_count_mismatches += 1;
            match plan.envelope.as_ref().and_then(|e| e.can_equal_observed) {
                Some(true) => self.random_mismatches_with_equal_vector += 1,
                None => self.random_mismatches_unresolved += 1,
                Some(false) => {}
            }
        }
        let mut evidence = BTreeMap::new();
        let mut extra = 0;
        let mut overlap = 0;
        let mut outside = 0;
        for (id, &seen) in &obs.spawned {
            let n = plan.expected.get(id).copied().unwrap_or(0);
            let more = seen.saturating_sub(n);
            let summons = obs.summon_finishes.get(id).copied().unwrap_or(0);
            let unharmful = obs.unharmful_finishes.get(id).copied().unwrap_or(0);
            let maximum = plan
                .envelope
                .as_ref()
                .map(|e| e.maximum.get(id).copied().unwrap_or(0));
            let beyond = maximum.map(|m| seen.saturating_sub(m));
            extra += more;
            overlap += more.min(summons);
            outside += beyond.unwrap_or(0);
            if n == 0 {
                self.absent_enemy_extra += more;
            } else {
                self.repeated_enemy_extra += more;
            }
            if more > 0 || summons > 0 || unharmful > 0 {
                evidence.insert(id,json!({"observed":seen,"scheduled_total":n,"extra":more,
                    "modeled_max":maximum,"beyond_modeled_max":beyond,
                    "summon_finishes":summons,"unharmful_finishes":unharmful,
                    "summon_finish_overlap":more.min(summons),"remaining_after_overlap":more.saturating_sub(summons)}));
            }
        }
        self.outside_selected_schedule += usize::from(extra > 0);
        self.summon_finish_overlap += overlap;
        self.remaining_after_overlap += extra - overlap;
        self.beyond_modeled_max += outside;
        self.unknown_modeled_max += usize::from(plan.envelope.is_none());
        json!({"extra":extra,"summon_finish_overlap":overlap,"remaining_after_overlap":extra-overlap,
            "beyond_modeled_max":plan.envelope.as_ref().map(|_|outside),"by_enemy":evidence,
            "branch_counts":plan.envelope,"schedule_warnings":plan.schedule_warnings})
    }
}
