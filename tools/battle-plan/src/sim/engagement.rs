use super::*;
use frames::Flag;

mod dyegrd;

#[derive(Clone, Serialize)]
pub(super) struct Engagement {
    since: u32,
    pub peers: Vec<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dyegrd: Option<dyegrd::State>,
}

impl Engagement {
    pub fn new(def: &crate::stage::Enemy, tick: u32) -> Option<Box<Self>> {
        let dyegrd = def
            .abilities
            .dyegrd
            .map(|rule| dyegrd::State::new(rule, tick));
        (def.miner() || def.abilities.miner_engagement.is_some() || dyegrd.is_some()).then(|| {
            Box::new(Self {
                since: tick,
                peers: Vec::new(),
                dyegrd,
            })
        })
    }
    pub fn stamp(&self, push: &mut impl FnMut(u64)) {
        push((u64::from(self.since) << 32) | self.peers.len() as u64);
        for &peer in &self.peers {
            push(peer as u64)
        }
        if let Some(state) = &self.dyegrd {
            state.stamp(push);
        }
    }
}

impl Target {
    pub(super) fn engaged(&self) -> bool {
        self.engagement
            .as_ref()
            .is_some_and(|v| !v.peers.is_empty())
    }
}

impl World {
    pub(super) fn engage_miners(&mut self, s: &Stage, i: usize) {
        let e = &self.active[i];
        let Some(link) = &e.engagement else { return };
        let rule = s.enemies[e.spawn.enemy].abilities.miner_engagement;
        let check = rule.is_some() && health::periodic(self.tick.saturating_sub(link.since), 0.3);
        if !check && link.peers.is_empty() {
            return;
        }
        let origin = e.position;
        let actor = e.spawn.ordinal;
        let visible = e.hp > 0 && e.cell(s) != HIDDEN;
        let mut index = 0;
        // 入场采用碰撞体，离开按中心距离。退场立即解除，不能等到下一次扫描。
        while let Some(&peer) = self.active[i]
            .engagement
            .as_ref()
            .and_then(|link| link.peers.get(index))
        {
            let other = self
                .active
                .iter()
                .position(|target| target.spawn.ordinal == peer);
            let release = !visible
                || other.is_none_or(|j| {
                    let target = &self.active[j];
                    target.hp <= 0
                        || target.cell(s) == HIDDEN
                        || (check
                            && rule.is_some_and(|r| {
                                origin.distance2(target.position) > r.release_radius.powi(2)
                            }))
                });
            if !release {
                index += 1;
                continue;
            }
            self.active[i]
                .engagement
                .as_mut()
                .unwrap()
                .peers
                .remove(index);
            if let Some(j) = other
                && let Some(other) = &mut self.active[j].engagement
            {
                other.peers.retain(|&v| v != actor);
            }
            record!(self.journal,"kind":"engagement_end","unit":format!("e:{actor}"),"target":format!("e:{peer}"));
        }
        let Some(spec) = rule else { return };
        if !check
            || !visible
            || self.active[i].engagement.as_ref().unwrap().peers.len() >= usize::from(spec.capacity)
        {
            return;
        }
        let Some(j) = self
            .active
            .iter()
            .enumerate()
            .filter(|(_, target)| {
                target.hp > 0
                    && s.enemies[target.spawn.enemy].miner()
                    && !target.engaged()
                    && target.cell(s) != HIDDEN
                    && target.overlaps(s, origin, spec.radius)
            })
            .min_by(|(_, a), (_, b)| {
                origin
                    .distance2(a.position)
                    .total_cmp(&origin.distance2(b.position))
                    .then(a.spawn.ordinal.cmp(&b.spawn.ordinal))
            })
            .map(|(i, _)| i)
        else {
            return;
        };
        let peer = self.active[j].spawn.ordinal;
        self.active[i].engagement.as_mut().unwrap().peers.push(peer);
        self.active[j]
            .engagement
            .as_mut()
            .unwrap()
            .peers
            .push(actor);
        self.triggered.add(Flag::MinerEngagement);
        record!(self.journal,"kind":"engagement","unit":format!("e:{actor}"),"target":format!("e:{peer}"));
    }
}
