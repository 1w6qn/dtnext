use crate::grant::grant_rewards_with_chars;
use dtnext_rules_core::mission::ActivityClaim;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::GrantOutcome;
use std::collections::{BTreeSet, HashMap};

pub(crate) mod slots;

pub(crate) fn unique<T: Copy + Ord>(ids: impl IntoIterator<Item = T>) -> impl Iterator<Item = T> {
    let mut seen = BTreeSet::new();
    ids.into_iter().filter(move |id| seen.insert(*id))
}

#[track_caller]
pub(crate) fn mark(
    state: &mut PlayerState,
    path: &[&str],
    value: impl Into<Value>,
    rule: &'static str,
) -> RuleResult {
    if state.set_value(path, value.into())? {
        state.record_rule(rule);
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) enum Selection<'a> {
    All,
    One(&'a str),
    List(&'a [String]),
}

impl<'a> Selection<'a> {
    pub fn one_or_all(id: Option<&'a str>) -> Self {
        id.map_or(Self::All, Self::One)
    }

    pub fn missions(activity: &str, claim: ActivityClaim<'a>) -> Self {
        match claim {
            ActivityClaim::Single(id) => Self::One(id),
            ActivityClaim::List(ids) => Self::List(ids),
            ActivityClaim::Group(id) if id == activity => Self::All,
            ActivityClaim::Group(_) => Self::List(&[]),
        }
    }

    pub fn includes(self, key: &str) -> bool {
        match self {
            Self::All => true,
            Self::One(id) => id == key,
            Self::List(ids) => ids.iter().any(|id| id == key),
        }
    }

    pub fn select_once(self) -> impl FnMut(&'a str) -> bool + 'a {
        let mut seen = BTreeSet::new();
        move |id| self.includes(id) && seen.insert(id)
    }

    pub fn in_request_order<T: 'a>(
        self,
        mut rows: impl Iterator<Item = (&'a str, T)> + 'a,
    ) -> impl Iterator<Item = (&'a str, T)> + 'a {
        let mut all = None;
        let mut by_id = HashMap::new();
        let mut single = None;
        let mut requested: &[String] = &[];
        match self {
            Self::All => all = Some(rows),
            Self::One(id) => single = rows.find(|(key, _)| *key == id),
            Self::List(ids) if !ids.is_empty() => {
                requested = ids;
                for (key, row) in rows {
                    by_id.entry(key).or_insert(row);
                }
            }
            Self::List(_) => {}
        }
        all.into_iter().flatten()
            .chain(single)
            .chain(requested.iter().filter_map(move |id| by_id.remove_entry(id.as_str())))
    }

    pub fn require(self, matches: impl Fn(&str) -> bool, missing: &str) -> RuleResult {
        let found = match self {
            Self::All => true,
            Self::One(id) => matches(id),
            Self::List(ids) => ids.iter().all(|id| matches(id)),
        };
        RuleError::reject_if(!found, missing)
    }
}

pub(crate) struct Milestone {
    pub id: String,
    pub points: i64,
    pub reward: RewardBundle,
}

pub(crate) enum Requirement {
    Points(i64),
    PointsOrClaimed { points: i64, claimed: bool },
    Timed { points: i64, since: i64 },
}

pub(crate) struct Request<'a> {
    pub selection: Selection<'a>,
    pub points: i64,
    pub now: i64,
}

impl<'a> Request<'a> {
    pub fn one_or_all(id: Option<&'a str>, points: i64, now: i64) -> Self {
        Self {
            selection: Selection::one_or_all(id),
            points,
            now,
        }
    }

    pub fn accepts(&self, id: &str, requirement: Requirement) -> bool {
        self.selection.includes(id)
            && match requirement {
                Requirement::Points(required) => self.points >= required,
                Requirement::PointsOrClaimed { points, claimed } => {
                    claimed || self.points >= points
                }
                Requirement::Timed { points, since } => self.now >= since && self.points >= points,
            }
    }

    pub fn milestones(
        self,
        rows: Vec<Milestone>,
        missing: &str,
    ) -> RuleResult<Reached<String, RewardBundle>> {
        self.select(
            rows.into_iter()
                .map(|row| (row.id, Requirement::Points(row.points), row.reward)),
            missing,
        )
    }

    pub fn available<K: AsRef<str>, R>(
        &self,
        rows: impl IntoIterator<Item = (K, Requirement, R)>,
    ) -> Reached<K, R> {
        Reached(
            rows.into_iter()
                .filter_map(|(id, requirement, reward)| {
                    self.accepts(id.as_ref(), requirement)
                        .then_some((id, reward))
                })
                .collect(),
        )
    }

    pub fn select<K: AsRef<str>, R>(
        self,
        rows: impl IntoIterator<Item = (K, Requirement, R)>,
        missing: &str,
    ) -> RuleResult<Reached<K, R>> {
        self.selection.reached(self.available(rows).0, missing)
    }
}

impl Selection<'_> {
    pub fn ordered<'a, R>(
        self,
        mut rows: Vec<(i64, &'a str, R)>,
        missing: &str,
    ) -> RuleResult<Reached<&'a str, R>> {
        if let Self::List(ids) = self {
            RuleError::reject_if(rows.len() != unique(ids).count(), missing)?;
        }
        rows.sort_by_key(|(order, id, _)| (*order, *id));
        self.reached(
            rows.into_iter()
                .map(|(_, id, reward)| (id, reward))
                .collect(),
            missing,
        )
    }

    // 先核对已达成的档位，再过滤已领记录。已领档位仍然是有效请求。
    pub fn reached<K: AsRef<str>, R>(
        self,
        rows: Vec<(K, R)>,
        missing: &str,
    ) -> RuleResult<Reached<K, R>> {
        self.require(|id| rows.iter().any(|(key, _)| key.as_ref() == id), missing)?;
        Ok(Reached(rows))
    }
}

pub(crate) struct Reached<K, R>(Vec<(K, R)>);

pub(crate) struct Batch {
    pub ids: Vec<String>,
    pub rewards: Vec<RewardBundle>,
}

impl<K: Into<String> + AsRef<str>, R> Reached<K, R> {
    pub fn prepare<I: IntoIterator<Item = RewardBundle>, T: PartialEq<str>>(
        self,
        got: &[T],
        mut resolve: impl FnMut(&str, R) -> RuleResult<I>,
    ) -> RuleResult<Batch> {
        Batch::collect(self.0.into_iter().map(Ok), got, |key, row| {
            resolve(key, row).map(Some)
        })
    }
}

impl<K: Into<String> + AsRef<str>> Reached<K, RewardBundle> {
    pub fn direct(self, got: &[impl PartialEq<str>]) -> RuleResult<Batch> {
        self.prepare(got, |_, reward| Ok([reward]))
    }
}

pub(crate) enum Medals<'a> {
    None,
    Push(&'a str),
    Return(&'a str),
}

#[derive(Default)]
pub struct Claim {
    pub milestones: Vec<String>,
    pub items: Vec<Value>,
    pub medals: Vec<String>,
}

pub(crate) fn claimed(state: &mut PlayerState, path: &[&str]) -> serde_json::Result<Vec<String>> {
    state
        .get(path)
        .filter(|value| !value.is_null())
        .map(serde_json::from_value)
        .transpose()
        .map(Option::unwrap_or_default)
}

pub(crate) fn claimed_values(state: &mut PlayerState, path: &[&str]) -> Vec<Value> {
    match state.get(path) {
        Some(Value::Array(got)) => got,
        _ => Vec::new(),
    }
}

#[track_caller]
pub(crate) fn append_claimed<T: From<String> + serde::Serialize>(
    state: &mut PlayerState,
    path: &[&str],
    mut got: Vec<T>,
    ids: impl IntoIterator<Item = String>,
) -> RuleResult {
    got.extend(ids.into_iter().map(T::from));
    state.set_value(path, json!(got))?;
    Ok(())
}

impl Batch {
    pub fn collect<K: Into<String> + AsRef<str>, R, I: IntoIterator<Item = RewardBundle>>(
        rows: impl IntoIterator<Item = RuleResult<(K, R)>>,
        got: &[impl PartialEq<str>],
        mut resolve: impl FnMut(&str, R) -> RuleResult<Option<I>>,
    ) -> RuleResult<Self> {
        let mut ids = Vec::new();
        let mut rewards = Vec::new();
        let mut seen = BTreeSet::new();
        for entry in rows {
            let (id, row) = entry?;
            let key = id.as_ref();
            if got.iter().any(|item| item == key) || seen.contains(key) {
                continue;
            }
            let Some(bundle) = resolve(key, row)? else {
                continue;
            };
            seen.insert(key.to_owned());
            rewards.extend(bundle);
            ids.push(id.into());
        }
        Ok(Self { ids, rewards })
    }

    #[track_caller]
    pub fn issue(
        &self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
    ) -> RuleResult<GrantOutcome> {
        let outcome = grant_rewards_with_chars(state, package, now, &self.rewards)?;
        if !self.ids.is_empty() {
            state.record_rule("积分达标并领取里程碑奖励");
        }
        Ok(outcome)
    }

    #[track_caller]
    pub fn grant(self, state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<Claim> {
        let items = self.issue(state, package, now)?.reward_items;
        Ok(Claim {
            milestones: self.ids,
            items,
            medals: Vec::new(),
        })
    }

    #[track_caller]
    pub fn grant_recorded<T: From<String> + serde::Serialize>(
        mut self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        path: &[&str],
        got: Vec<T>,
        medals: Medals<'_>,
    ) -> RuleResult<Claim> {
        if let ["activity", _, edition, ..] = path {
            self.rewards = dtnext_rules_core::reward::replicate_rewards(state, package, edition, self.rewards)?;
        }
        self.grant(state, package, now)?
            .record(state, package, now, path, got, medals)
    }
}

impl Claim {
    pub(crate) fn record<T: From<String> + serde::Serialize>(
        mut self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        path: &[&str],
        got: Vec<T>,
        medals: Medals<'_>,
    ) -> RuleResult<Self> {
        if self.milestones.is_empty() {
            return Ok(self);
        }
        append_claimed(state, path, got, self.milestones.iter().cloned())?;
        match medals {
            Medals::None => {}
            Medals::Push(id) => {
                crate::system_push::settle_activity_medals(state, package, now, id)?;
            }
            Medals::Return(id) => {
                self.medals =
                    crate::medal_progress::settle_ungrouped_medals(state, package, now, id)?;
            }
        }
        Ok(self)
    }
}
