//! Explicit offline scenario binding. Random selection in the game is not
//! inferred: a scenario means one authored alternative per (wave, fragment,
//! group), plus its local pack. Never discard blank or zero-weight choices,
//! fabricate a native seed or relabel a single branch as a general solution.
use crate::{
    Catalog, End, Entry, Observation, Options, Outcome, Plan, Stage, World, compact, map::Board,
    rules::Rules, source::Identity,
};
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{Record, resources::sha256};
use dtnext_plan_stream::Budget;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub const ASSUMPTION: &str = "在每个波次的每个片段内，每组假定选一项，并带出同包动作。包含空项；不预测客户端随机数、概率、刷新条件或特殊装置。";
pub const MAX_CASES: u64 = 4096;
type Location = (usize, usize, usize);

#[derive(Debug, Serialize)]
pub struct Deck {
    pub groups: Vec<Group>,
    pub variants: u64,
}
#[derive(Debug, Serialize)]
pub struct Group {
    pub wave: usize,
    pub fragment: usize,
    pub key: String,
    /// choice = (index / stride) % options.len()
    pub stride: u64,
    pub options: Vec<Choice>,
}
#[derive(Debug, Serialize)]
pub struct Choice {
    pub weight: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pack: Option<String>,
    pub source: Card,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub linked: Vec<Card>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Card {
    pub action: usize,
    pub kind: &'static str,
    pub key: String,
    pub count: i64,
    pub route: Option<usize>,
    pub pre_delay: f32,
    pub interval: f32,
}
impl Deck {
    pub(crate) fn read(
        c: &Catalog,
        row: Record<'_>,
        buf: &[u8],
        rules: &Rules,
        b: &Budget,
    ) -> Result<Self> {
        let mut groups = vec![];
        let mut total = 1u64;
        for (wave, w) in row.records("Waves").enumerate() {
            for (fragment, f) in w.records("Fragments").enumerate() {
                let mut local = BTreeMap::<String, Vec<Choice>>::new();
                let mut packs = BTreeMap::<&str, Vec<Card>>::new();
                let mut anchors = BTreeSet::new();
                for (action, a) in f.records("Actions").enumerate() {
                    if b.should_stop() {
                        bail!("interrupted")
                    }
                    let flags = c.layout.flags(buf, a)?;
                    if !flags.random
                        || flags
                            .hidden
                            .is_some_and(|h| !rules.hidden.get(h).copied().unwrap_or(false))
                    {
                        continue;
                    }
                    let key = a.str("Key").unwrap_or_default().to_owned();
                    let kind = match a.i64("ActionType").unwrap_or_default() {
                        0 if !key.is_empty() => "spawn",
                        6 if !key.is_empty() => "device",
                        0 | 6 | 13 => "empty",
                        _ => bail!("unsupported_random_action"),
                    };
                    let route = if kind == "spawn" {
                        Some(c.layout.route(buf, a)?.0)
                    } else {
                        None
                    };
                    let card = Card {
                        action,
                        kind,
                        key,
                        count: a.i64("Count").unwrap_or_default(),
                        route,
                        pre_delay: a.f32("PreDelay").unwrap_or_default(),
                        interval: a.f32("Interval").unwrap_or_default(),
                    };
                    if let Some(name) = flags.group {
                        if let Some(pack) = flags.pack {
                            // Ambiguous anchors could make two different groups
                            // fire each other's choices. Reject, never flatten.
                            ensure!(anchors.insert(pack), "ambiguous_random_pack");
                        }
                        local.entry(name.to_owned()).or_default().push(Choice {
                            weight: c.layout.weight(buf, a)?,
                            pack: flags.pack.map(str::to_owned),
                            source: card,
                            linked: vec![],
                        });
                    } else if let Some(pack) = flags.pack {
                        packs.entry(pack).or_default().push(card);
                    }
                }
                for (key, mut options) in local {
                    let stride = total;
                    total = total
                        .checked_mul(options.len() as u64)
                        .context("variant_count_overflow")?;
                    for entry in &mut options {
                        if let Some(pack) = entry.pack.as_deref() {
                            entry.linked = packs.remove(pack).unwrap_or_default()
                        }
                    }
                    groups.push(Group {
                        wave,
                        fragment,
                        key,
                        stride,
                        options,
                    });
                }
                ensure!(packs.is_empty(), "unlinked_random_pack");
            }
        }
        Ok(Self {
            groups,
            variants: total,
        })
    }
    pub(crate) fn select(&self, index: u64) -> Result<BTreeSet<Location>> {
        ensure!(!self.groups.is_empty(), "stage_has_no_choice_groups");
        ensure!(
            index < self.variants,
            "variant_out_of_range: {index} >= {}",
            self.variants
        );
        let mut active = BTreeSet::new();
        for g in &self.groups {
            let item = &g.options[((index / g.stride) % g.options.len() as u64) as usize];
            for card in std::iter::once(&item.source).chain(&item.linked) {
                active.insert((g.wave, g.fragment, card.action));
            }
        }
        Ok(active)
    }
}
impl Catalog {
    pub fn variants(&self, key: &str, b: &Budget) -> Result<(Identity, Deck)> {
        let e = self.stage(key)?;
        let (row, bytes, id) = self.root(e)?;
        let mut warnings = BTreeSet::new();
        let mut board = Board::load(row, &mut warnings)?;
        let mut ops = self.roster.ops.clone();
        let rules = Rules::load(e, row, &mut board, &mut ops, &mut warnings)?;
        Ok((id, Deck::read(self, row, bytes, &rules, b)?))
    }
}

#[derive(Debug, Serialize)]
pub struct Counterexample {
    pub variant: u64,
    pub tick: u32,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
}
#[derive(Debug, Serialize)]
pub struct Certificate {
    pub assumption: &'static str,
    pub source_fingerprint: String,
    pub variants: u64,
    pub checked: u64,
    pub all_model_perfect: bool,
    pub warnings: BTreeSet<String>,
    pub min_kills: Option<usize>,
    pub max_kills: Option<usize>,
    pub latest_tick: u32,
    pub max_deaths: usize,
    pub digest: Option<String>,
    pub failed: Option<Counterexample>,
}

/// Replay one *fixed* list of actions, at identical timestamps, under every
/// bounded assignment. A successful proof covers the discrete model only.
/// Never substitute a policy that silently adapts its deployment times.
fn certify(
    c: &Catalog,
    e: &Entry,
    plan: &Plan,
    total: u64,
    b: &Budget,
    early: &BTreeSet<u64>,
) -> Result<Certificate> {
    ensure!(
        plan.observation == Observation::default(),
        "cross_variant_verification_requires_fresh_start"
    );
    ensure!(plan.identity.variant.is_some(), "missing_variant_selection");
    ensure!(
        (1..=MAX_CASES).contains(&total),
        "variant_limit: {total} > {MAX_CASES}"
    );
    c.verify(plan, b)?;
    let mut proof = Certificate {
        assumption: ASSUMPTION,
        source_fingerprint: plan.fingerprint.clone(),
        variants: total,
        checked: 0,
        all_model_perfect: false,
        warnings: BTreeSet::new(),
        min_kills: None,
        max_kills: None,
        latest_tick: 0,
        max_deaths: 0,
        digest: None,
        failed: None,
    };
    // Screen the cheapest known counterexamples first. The certificate is
    // hashed in the original canonical order, independent of the search.
    let mut evidence = plan.fingerprint.as_bytes().to_vec();
    let base = evidence.len();
    evidence.resize(base + 64 * total as usize, 0);
    ensure!(
        early.last().is_none_or(|i| *i < total),
        "invalid_branch_probe"
    );
    for variant in early
        .iter()
        .copied()
        .chain((0..total).filter(|i| !early.contains(i)))
    {
        if b.should_stop() {
            bail!("interrupted")
        }
        let s = Stage::load_variant(c, e, b, Some(variant))
            .with_context(|| format!("variant_{variant}_not_modeled"))?;
        let mut w = World::observe(&s, &Observation::default(), b)?;
        let replay = w.replay(&s, &plan.actions, &plan.skills, b);
        if b.should_stop() {
            bail!("interrupted")
        }
        proof.warnings.extend(s.warnings);
        proof.checked += 1;
        let o = match replay {
            Ok(o) if o.end == End::Perfect => o,
            result => {
                let (reason, outcome) = match result {
                    Ok(o) => ("not_perfect".into(), Some(o)),
                    Err(err) => (err.to_string(), None),
                };
                proof.failed = Some(Counterexample {
                    variant,
                    tick: w.tick,
                    reason,
                    outcome,
                });
                return Ok(proof);
            }
        };
        proof.min_kills = Some(proof.min_kills.map_or(o.kills, |n| n.min(o.kills)));
        proof.max_kills = Some(proof.max_kills.map_or(o.kills, |n| n.max(o.kills)));
        proof.max_deaths = proof.max_deaths.max(o.deaths);
        proof.latest_tick = proof.latest_tick.max(o.tick);
        let offset = base + 64 * variant as usize;
        evidence[offset..offset + 64]
            .copy_from_slice(sha256(&serde_json::to_vec(&(variant, &o))?).as_bytes());
    }
    proof.digest = Some(sha256(&evidence));
    if b.should_stop() {
        bail!("interrupted")
    }
    proof.all_model_perfect = true;
    Ok(proof)
}

pub fn verify_all(c: &Catalog, p: &Plan, b: &Budget) -> Result<Certificate> {
    let key = &p.identity.stage;
    let (_, deck) = c.variants(key, b)?;
    certify(c, c.stage(key)?, p, deck.variants, b, &BTreeSet::new())
}

#[derive(Debug, Serialize)]
pub struct RobustReport {
    pub assumption: &'static str,
    pub client_verified: bool,
    pub stage: String,
    pub variants: u64,
    pub rounds: u32,
    pub replays: u64,
    pub attempts: u64,
    pub rejected: u64,
    pub stop: &'static str,
    pub model_clear: bool,
    pub quality: Option<&'static str>,
    pub plan: Option<Plan>,
    pub certificate: Option<Certificate>,
    pub last_counterexample: Option<Counterexample>,
    pub elapsed_us: u64,
}
impl RobustReport {
    fn check(
        &mut self,
        c: &Catalog,
        e: &Entry,
        p: &Plan,
        b: &Budget,
        early: &mut BTreeSet<u64>,
    ) -> Result<bool> {
        let report = certify(c, e, p, self.variants, b, early)?;
        self.replays += report.checked;
        if !report.all_model_perfect {
            if let Some(f) = &report.failed {
                early.insert(f.variant);
            }
            self.last_counterexample = report.failed;
            return Ok(false);
        }
        self.plan = Some(p.clone());
        self.certificate = Some(report);
        self.last_counterexample = None;
        self.stop = "perfect";
        self.model_clear = true;
        self.quality = Some("perfect");
        Ok(true)
    }
}

/// Counterexample-guided search. Each failing assignment seeds the next
/// search. Use a common end-to-end budget, not a fresh deadline per branch.
pub fn robust(
    c: &Catalog,
    key: &str,
    opts: Options,
    rounds: u32,
    b: &Budget,
) -> Result<RobustReport> {
    ensure!((1..=1024).contains(&rounds), "invalid_round_count");
    let e = c.stage(key)?;
    let mut report = RobustReport {
        assumption: ASSUMPTION,
        client_verified: false,
        stage: e.id.clone(),
        variants: 0,
        rounds: 0,
        replays: 0,
        attempts: 0,
        rejected: 0,
        stop: "exhausted",
        quality: None,
        model_clear: false,
        plan: None,
        certificate: None,
        last_counterexample: None,
        elapsed_us: 0,
    };
    let mut search = || -> Result<()> {
        let (_, deck) = c.variants(key, b)?;
        ensure!(!deck.groups.is_empty(), "stage_has_no_choice_groups");
        report.variants = deck.variants;
        ensure!(
            deck.variants <= MAX_CASES,
            "variant_limit: {} > {MAX_CASES}",
            deck.variants
        );
        // Start with a candidate that covers the higher-count alternatives.
        // The actual proof still covers zero-count options as well.
        let mut focus = 0;
        let mut early = BTreeSet::from([0, deck.variants - 1]);
        for g in &deck.groups {
            let last = (g.options.len() as u64 - 1) * g.stride;
            early.insert(last);
            early.insert(deck.variants - 1 - last);
            let heaviest = g.options.iter().enumerate().max_by_key(|(i, o)| {
                let mut count = 0i64;
                let mut last_spawn = 0u32;
                for card in std::iter::once(&o.source).chain(&o.linked) {
                    if card.kind != "spawn" {
                        continue;
                    }
                    count = count.saturating_add(card.count.max(0));
                    last_spawn = last_spawn.max(
                        ((card.pre_delay + card.interval * (card.count as f32 - 1.).max(0.))
                            * crate::roster::FPS as f32) as u32,
                    );
                }
                (count, last_spawn, *i)
            });
            focus += g.stride * heaviest.context("empty_random_group")?.0 as u64;
        }
        early.insert(focus);
        // Both extremes are cheap to try. A heavy wave often needs a long
        // tail, whereas a sparse wave may demand a much shorter timeline.
        let initial = focus;
        let mut seen = BTreeSet::new();
        for i in 0..rounds {
            if b.should_stop() {
                break;
            }
            report.rounds = i + 1;
            let baseline = i == 1 && initial != 0;
            if baseline {
                focus = 0
            }
            let s = Stage::load_variant(c, e, b, Some(focus))?;
            let prep = Arc::new(crate::Prepared::new(s, b)?);
            let seed = if baseline {
                opts.seed
            } else {
                opts.seed
                    .wrapping_add(u64::from(i).wrapping_mul(0x9e37_79b9_7f4a_7c15))
            };
            let r = prep.plan(Observation::default(), Options { seed, ..opts }, b, |_| {})?;
            report.attempts += r.steps;
            report.rejected += r.rejected;
            let Some(mut best) = r.best.filter(|p| p.plan.outcome.end == End::Perfect) else {
                focus = (focus + 1) % deck.variants;
                continue;
            };
            // Identical fixed commands have identical meaning on every
            // branch, even if they came from a different source variant.
            let key = |p: &Plan| serde_json::to_vec(&(&p.actions, &p.skills));
            if !seen.insert(key(&best.plan)?) {
                focus = (focus + 1) % deck.variants;
                continue;
            }
            if report.check(c, e, &best.plan, b, &mut early)? {
                break;
            }
            // A shorter wave may end before a late deployment or activation.
            // Remove only the commands after the earliest witnessed finish;
            // never waive replay's requirement that every command ran.
            let mut end = best.plan.outcome.tick;
            while let Some(f) = &report.last_counterexample {
                if b.should_stop() || f.reason != "unplayed_action" || f.tick >= end {
                    break;
                }
                end = f.tick;
                let mut trial = best.plan.clone();
                trial.actions.retain(|a| a.tick <= end);
                trial.skills.retain(|a| a.tick <= end);
                if !seen.insert(key(&trial)?) {
                    break;
                }
                let mut w = World::observe(&prep.stage, &trial.observation, b)?;
                let Ok(outcome) = w.replay(&prep.stage, &trial.actions, &trial.skills, b) else {
                    break;
                };
                if outcome.end != End::Perfect {
                    break;
                }
                let p = Plan::create(
                    &prep.stage,
                    &trial.observation,
                    trial.actions,
                    trial.skills,
                    outcome,
                )?;
                if report.check(c, e, &p, b, &mut early)? {
                    break;
                }
            }
            if report.model_clear || b.should_stop() {
                break;
            }
            compact(&prep.stage, &mut best.plan, b)?;
            if seen.insert(key(&best.plan)?) && report.check(c, e, &best.plan, b, &mut early)? {
                break;
            }
            focus = report
                .last_counterexample
                .as_ref()
                .map_or((focus + 1) % deck.variants, |f| f.variant);
        }
        Ok(())
    };
    let result = search();
    if report.plan.is_none() && b.should_stop() {
        report.stop = "deadline"
    } else {
        result?
    }
    report.elapsed_us = b.elapsed().as_micros().min(u64::MAX as u128) as u64;
    Ok(report)
}
