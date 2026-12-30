//! 每个片段独立选组和删包。枚举时也保留空项和零权重项。
mod sample;

use crate::{
    Catalog, End, Entry, Observation, Options, Outcome, Plan, Stage, World, compact, rules::Rules,
    source::Identity,
};
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{Record, resources::sha256};
use dtnext_plan_stream::Budget;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const ASSUMPTION: &str = "每个片段内每组选一项。未选或空键动作会删除同包动作。枚举包含零权重选项，不预测客户端随机数、刷新条件或特殊装置。";
pub const MAX_CASES: u64 = 4096;
pub(crate) type Location = (usize, usize, usize);

#[derive(Debug, Serialize)]
pub struct Deck {
    pub groups: Vec<Group>,
    pub variants: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) shared_packs: Vec<Pack>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Pack {
    pub wave: usize,
    pub fragment: usize,
    pub key: String,
    pub anchors: Vec<usize>,
    pub members: Vec<Card>,
}

impl Pack {
    pub(crate) fn apply(&self, active: &mut BTreeSet<Location>) {
        let loc = |action| (self.wave, self.fragment, action);
        // 客户端对淘汰项记下包名，再从当前片段倒序删除同包的所有动作。
        // 多个组共用一包时，只有所有锚点都入选，这包才会保留。
        if self.anchors.iter().all(|&n| active.contains(&loc(n))) {
            active.extend(self.members.iter().map(|a| loc(a.action)));
        } else {
            for &n in &self.anchors {
                active.remove(&loc(n));
            }
        }
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct Draw {
    pub wave: usize,
    pub fragment: usize,
    pub group: String,
    pub bound: u64,
    pub roll: u64,
    pub sample: u32,
    pub stream: &'static str,
    // 肉鸽先抽槽位，所需箱型在该槽位没有匹配动作时仍消耗一次抽签。
    pub action: Option<usize>,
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
impl Choice {
    pub(crate) fn cards(&self) -> impl Iterator<Item = &Card> {
        std::iter::once(&self.source)
            .chain(&self.linked)
            .filter(|_| !self.source.key.is_empty())
    }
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
        let mut deck = Self::weighted(c, row, buf, rules, b)?;
        let mut count = 1u64;
        for group in &mut deck.groups {
            group.stride = count;
            count = count
                .checked_mul(group.options.len() as u64)
                .context("variant_count_overflow")?;
        }
        deck.variants = count;
        Ok(deck)
    }

    pub(crate) fn weighted(
        c: &Catalog,
        row: Record<'_>,
        buf: &[u8],
        rules: &Rules,
        b: &Budget,
    ) -> Result<Self> {
        let mut groups = vec![];
        let mut shared_packs = Vec::new();
        for (wave, w) in row.records("Waves").enumerate() {
            for (fragment, f) in w.records("Fragments").enumerate() {
                let mut local = BTreeMap::<String, Vec<Choice>>::new();
                let mut packs = BTreeMap::<&str, Vec<Card>>::new();
                let mut anchors = BTreeMap::<&str, Vec<usize>>::new();
                for (action, a) in f.records("Actions").enumerate() {
                    if b.should_stop() {
                        bail!("interrupted")
                    }
                    let flags = c.layout.flags(buf, a)?;
                    if !flags.random || !rules.group_enabled(flags.hidden) {
                        continue;
                    }
                    let key = a.str("Key").unwrap_or_default().to_owned();
                    let kind = match a.i64("ActionType").unwrap_or_default() {
                        0 if !key.is_empty() => "spawn",
                        // 路径预览和图鉴提示沿用已选动作时标，不产生额外敌人。
                        1 => "preview_cursor",
                        5 => "display_enemy_info",
                        6 if !key.is_empty() => "device",
                        10 if !key.is_empty() => "withdraw_predefined",
                        0 | 6 | 10 | 13 => "empty",
                        _ => bail!("unsupported_random_action"),
                    };
                    let route = if matches!(kind, "spawn" | "preview_cursor") {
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
                            anchors.entry(pack).or_default().push(action);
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
                let mut ordered: Vec<_> = local.into_iter().collect();
                ordered.sort_by_key(|(_, items)| items[0].source.action);
                for (key, mut options) in ordered {
                    for entry in &mut options {
                        if let Some(pack) = entry.pack.as_deref()
                            && anchors[pack].len() == 1
                        {
                            entry.linked = packs.remove(pack).unwrap_or_default();
                            anchors.remove(pack);
                        }
                    }
                    groups.push(Group {
                        wave,
                        fragment,
                        key,
                        stride: 0,
                        options,
                    });
                }
                for (key, indices) in anchors {
                    shared_packs.push(Pack {
                        wave,
                        fragment,
                        key: key.into(),
                        anchors: indices,
                        members: packs.remove(key).unwrap_or_default(),
                    });
                }
                for (key, members) in packs {
                    shared_packs.push(Pack {
                        wave,
                        fragment,
                        key: key.into(),
                        anchors: Vec::new(),
                        members,
                    });
                }
            }
        }
        Ok(Self {
            groups,
            shared_packs,
            variants: 0,
        })
    }
    pub(crate) fn apply_packs(&self, active: &mut BTreeSet<Location>) {
        for pack in &self.shared_packs {
            pack.apply(active);
        }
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
            for card in item.cards() {
                active.insert((g.wave, g.fragment, card.action));
            }
        }
        self.apply_packs(&mut active);
        Ok(active)
    }
}
impl Catalog {
    pub fn variants(&self, key: &str, b: &Budget) -> Result<(Identity, Deck)> {
        ensure!(self.battle_seed.is_none(), "假设分支不能绑定战斗种子");
        let e = self.stage(key)?;
        let (row, bytes, id) = self.root(e)?;
        self.context.check_basement(e, self, row, bytes)?;
        let (_, _, rules) = Rules::load(
            &self.pkg,
            e,
            row,
            bytes,
            &self.roster.ops,
            &crate::stage::presets::read(&self.pkg, row, e.difficulty, e.predefined)?,
            &self.context,
            &mut BTreeSet::new(),
        )?;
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
#[derive(Debug, Default, Serialize)]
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

/// Every assignment must clear with identical commands and timestamps.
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
        ..Certificate::default()
    };
    // 优先检查边界分支和已知反例，摘要始终按分支编号排列。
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
        let assessment = crate::frames::Assessment::new(&s, &w);
        proof.warnings.extend(s.warnings);
        proof.checked += 1;
        let o = match replay {
            Ok(o) if o.end == End::Perfect && assessment.gaps.is_empty() => o,
            result => {
                let (reason, outcome) = match result {
                    Ok(o) if !assessment.gaps.is_empty() => (assessment.gaps.join(", "), Some(o)),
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

#[derive(Debug, Default, Serialize)]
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
        stage: e.id.clone(),
        stop: "exhausted",
        ..RobustReport::default()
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
        let mut focus = 0;
        let mut early = BTreeSet::from([0, deck.variants - 1]);
        for g in &deck.groups {
            let last = (g.options.len() as u64 - 1) * g.stride;
            early.insert(last);
            early.insert(deck.variants - 1 - last);
            let heaviest = g.options.iter().enumerate().max_by_key(|(i, o)| {
                let mut count = 0i64;
                let mut last_spawn = 0u32;
                for card in o.cards() {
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
        let heaviest_variant = focus;
        let mut seen = BTreeSet::new();
        for i in 0..rounds {
            if b.should_stop() {
                break;
            }
            report.rounds = i + 1;
            let baseline = i == 1 && heaviest_variant != 0;
            if baseline {
                focus = 0
            }
            let prep = c.prepare(e, Some(focus), b)?;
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
            let timeline_key = |p: &Plan| serde_json::to_vec(&(&p.actions, &p.skills));
            if !seen.insert(timeline_key(&best.plan)?) {
                focus = (focus + 1) % deck.variants;
                continue;
            }
            if report.check(c, e, &best.plan, b, &mut early)? {
                break;
            }
            // Shorter waves can end before the last command. Replay rejects unplayed actions.
            let mut end = best.plan.outcome.tick;
            while let Some(f) = &report.last_counterexample {
                if b.should_stop() || f.reason != "unplayed_action" || f.tick >= end {
                    break;
                }
                end = f.tick;
                let mut trial = best.plan.clone();
                trial.actions.retain(|a| a.tick <= end);
                trial.skills.retain(|a| a.tick <= end);
                if !seen.insert(timeline_key(&trial)?) {
                    break;
                }
                let w = World::observe(&prep.stage, &trial.observation, b)?;
                let Some(p) = trial.replay_perfect(&prep.stage, w, b)? else {
                    break;
                };
                if report.check(c, e, &p, b, &mut early)? {
                    break;
                }
            }
            if report.model_clear || b.should_stop() {
                break;
            }
            compact(&prep.stage, &mut best.plan, b)?;
            if seen.insert(timeline_key(&best.plan)?)
                && report.check(c, e, &best.plan, b, &mut early)?
            {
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
