//! Necessary first-visit roles for very high Gold demand. This is an
//! optimistic packing problem, not a production or staffing simulation.
use super::*;

#[derive(Clone)]
pub(super) struct GoldRequirement {
    pub(super) controller: i64,
    pub(super) hunters: BTreeSet<i64>,
    pub(super) min_hunters: usize,
    pub(super) first_rate: i64,
    pub(super) first_premium: Option<OpeningPremium>,
    workers: BTreeMap<i64, (i64, bool)>,
    ranked: [Vec<(i64, i64)>; 2],
    base: i64,
    ordinary: i64,
    hunt: i64,
    hunt_per: i64,
    hunt_cap: i64,
}

#[derive(Clone)]
pub(super) struct OpeningPremium {
    pub(super) holder: i64,
    pub(super) stations: BTreeSet<String>,
    pub(super) cannot_keep_second: BTreeSet<String>,
    pub(super) final_new_required: Option<i64>,
    pub(super) first_new_required: i64,
}

impl OpeningPremium {
    pub(super) fn repeat_ban(&self, state: &mut PlayerState) -> Option<(i64, String)> {
        self.cannot_keep_second.iter().find(|slot| room_ids(state, slot).contains(&self.holder))
            .map(|slot| (self.holder, slot.clone()))
    }
}


impl GoldRequirement {
    /// Can any completion of these actual prefix seats attain the required
    /// first rate? The unused seats receive the strongest distinct people
    /// available for each possible hunter count, ignoring all other roles.
    pub(super) fn factory_can_reach(
        &self,
        members: impl IntoIterator<Item = i64>,
        left: usize,
        available: impl Fn(i64) -> bool,
    ) -> bool {
        if left > 3 {
            return true;
        }
        let mut own = 0_i64;
        let mut hunters = 0;
        for id in members.into_iter().filter(|&id| id > 0) {
            let Some(&(rate, hunter)) = self.workers.get(&id) else {
                return true;
            };
            own = own.saturating_add(rate);
            hunters += usize::from(hunter);
        }
        let mut best = [[0_i64; 4]; 2];
        let mut counts = [0_usize; 2];
        for (kind, ranked) in self.ranked.iter().enumerate() {
            for &(_, rate) in ranked.iter().filter(|&&(id, _)| available(id)).take(left) {
                let n = counts[kind] + 1;
                best[kind][n] = best[kind][n - 1].saturating_add(rate);
                counts[kind] = n;
            }
        }
        for extra in 0..=counts[1].min(left) {
            let other = (left - extra).min(counts[0]);
            let gain = self
                .hunt_per
                .saturating_mul(self.hunters.len() as i64)
                .saturating_mul((hunters + extra) as i64)
                .min(self.hunt_cap);
            let room = self
                .base
                .saturating_add(self.ordinary.max(self.hunt.saturating_add(gain)))
                .saturating_add(own)
                .saturating_add(best[0][other])
                .saturating_add(best[1][extra]);
            if room >= self.first_rate {
                return true;
            }
        }
        false
    }
}

#[derive(Clone, Copy)]
struct Team {
    used: u32,
    hunters: usize,
    gain: i64,
}

fn teams(workers: &[(i64, bool)]) -> Vec<Team> {
    fn expand(workers: &[(i64, bool)], i: usize, left: usize, team: Team, out: &mut Vec<Team>) {
        out.push(team);
        if left == 0 {
            return;
        }
        for j in i..workers.len() {
            let (rate, hunter) = workers[j];
            expand(
                workers,
                j + 1,
                left - 1,
                Team {
                    used: team.used | (1 << j),
                    hunters: team.hunters + usize::from(hunter),
                    gain: team.gain.saturating_add(rate),
                },
                out,
            );
        }
    }
    let mut out = Vec::new();
    expand(
        workers,
        0,
        3,
        Team {
            used: 0,
            hunters: 0,
            gain: 0,
        },
        &mut out,
    );
    out
}

fn can_pack(teams: &[Team], hunters: Option<usize>) -> bool {
    // Every listed triple of teams represents disjoint positive IDs.
    for (i, a) in teams.iter().enumerate() {
        for (j, b) in teams.iter().enumerate().skip(i) {
            let used = a.used | b.used;
            let count = a.hunters + b.hunters;
            if a.used & b.used != 0 || hunters.is_some_and(|n| count > n) {
                continue;
            }
            if teams[j..]
                .iter()
                .any(|c| c.used & used == 0 && hunters.is_none_or(|n| count + c.hunters == n))
            {
                return true;
            }
        }
    }
    false
}

pub(super) fn necessary(
    bound: &rules::room_speed::GoldCrewBound,
    pool: &[i64],
    rate: i64,
) -> Option<GoldRequirement> {
    if rate <= bound.prior_peak || pool.binary_search(&bound.hunt_holder).is_err() {
        return None;
    }
    let rates: BTreeMap<_, _> = bound
        .workers
        .iter()
        .map(|&(id, value, hunter)| (id, (value, hunter)))
        .collect();
    let mut ordinary = Vec::new();
    let mut nonhunter = Vec::new();
    let mut hunters = Vec::new();
    let mut ids = BTreeSet::new();
    for &id in pool.iter().filter(|&&id| id > 0) {
        let &(value, hunter) = rates.get(&id)?;
        ordinary.push((value, false));
        if id == bound.hunt_holder {
            continue;
        }
        if hunter {
            ids.insert(id);
            hunters.push((value, true));
        } else {
            nonhunter.push((value, false));
        }
    }
    // Nine positions total. Within either category a selected lower-rate
    // worker can be replaced by an unused, no-slower top-nine worker.
    let clip = |w: &mut Vec<(i64, bool)>| {
        w.sort_unstable_by_key(|&(rate, _)| std::cmp::Reverse(rate));
        w.truncate(9);
    };
    clip(&mut ordinary);
    let base = bound.base.saturating_add(bound.ordinary_control);
    let ordinary: Vec<_> = teams(&ordinary)
        .into_iter()
        .filter(|t| base.saturating_add(t.gain) >= rate)
        .collect();
    if can_pack(&ordinary, None) {
        return None;
    }
    clip(&mut hunters);
    clip(&mut nonhunter);
    nonhunter.extend(hunters);
    let hunt_teams = teams(&nonhunter);
    let viable = (0..=ids.len().min(9)).find(|&count| {
        let qualifying: Vec<_> = hunt_teams
            .iter()
            .copied()
            .filter(|t| {
                let local = bound
                    .hunt_per
                    .saturating_mul(count as i64)
                    .saturating_mul(t.hunters as i64)
                    .min(bound.hunt_cap);
                let controller = bound
                    .ordinary_control
                    .max(bound.hunt_control.saturating_add(local));
                bound.base.saturating_add(controller).saturating_add(t.gain) >= rate
            })
            .collect();
        can_pack(&qualifying, Some(count))
    })?;
    let mut ranked: [Vec<(i64, i64)>; 2] = [Vec::new(), Vec::new()];
    for &id in pool.iter().filter(|&&id| id > 0 && id != bound.hunt_holder) {
        let &(r, hunter) = rates.get(&id)?;
        ranked[usize::from(hunter)].push((id, r));
    }
    for list in &mut ranked {
        list.sort_unstable_by_key(|&(id, value)| (std::cmp::Reverse(value), id));
        list.truncate(9);
    }
    Some(GoldRequirement {
        controller: bound.hunt_holder,
        hunters: ids,
        min_hunters: viable,
        first_rate: rate,
        first_premium: None,
        workers: rates,
        ranked,
        base: bound.base,
        ordinary: bound.ordinary_control,
        hunt: bound.hunt_control,
        hunt_per: bound.hunt_per,
        hunt_cap: bound.hunt_cap,
    })
}

#[cfg(test)]
mod tests {
    use super::{necessary, rules};

    #[test]
    fn only_the_actual_first_trade_station_can_forbid_a_repeat() {
        let prem = super::OpeningPremium {
            holder: 11,
            stations: ["late".into(), "fast".into()].into(),
            final_new_required: None,
            first_new_required: 0,
            cannot_keep_second: ["late".into()].into(),
        };
        let mut state = super::PlayerState::from_save_str(r#"{"building":{"roomSlots":{
            "late":{"charInstIds":[5,11]},"fast":{"charInstIds":[]}
        }}}"#).unwrap();
        assert_eq!(prem.repeat_ban(&mut state), Some((11, "late".into())));
        state.set_value(&["building","roomSlots","late","charInstIds"], serde_json::json!([5])).unwrap();
        state.set_value(&["building","roomSlots","fast","charInstIds"], serde_json::json!([11])).unwrap();
        assert_eq!(prem.repeat_ban(&mut state), None);
    }

    #[test]
    fn distinct_gold_crews_require_the_controller_and_four_hunters() {
        let ordinary = [4501, 4001, 4001, 4001, 3501, 3001, 3001, 3001, 3001];
        let mut workers: Vec<_> = ordinary
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i as i64 + 1, v, false))
            .collect();
        workers.extend((10..=14).map(|id| (id, 1, true)));
        let bound = rules::room_speed::GoldCrewBound {
            prior_peak: 20604,
            base: 10300,
            ordinary_control: 800,
            hunt_control: 701,
            hunt_per: 1000,
            hunt_cap: 9000,
            hunt_holder: 14,
            workers,
        };
        let pool = [-1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14];
        let needed = necessary(&bound, &pool, 21879).unwrap();
        assert_eq!(needed.controller, 14);
        assert_eq!(needed.min_hunters, 4);
        assert_eq!(
            needed.hunters.iter().copied().collect::<Vec<_>>(),
            vec![10, 11, 12, 13]
        );
        assert!(!needed.factory_can_reach([6, 8, 9], 0, |_| true));
        assert!(needed.factory_can_reach([5, 10, 11], 0, |_| true));
        assert!(necessary(&bound, &pool, 20604).is_none());
    }
}
