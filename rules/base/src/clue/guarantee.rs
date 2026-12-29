use super::*;

fn solo_clue_rule<'a>(package: &'a Package, buff: &ActiveBuff) -> Option<(&'a str, i64)> {
    let text = buff.description.strip_prefix(
        "进驻会客室时，如果会客室内只有自身处于工作状态时，连续消耗超过<@cc.kw>",
    )?;
    let (points, tail) = text.split_once("</>点心情下一次<@cc.kw>必定</>获得<@cc.kw>")?;
    let name = tail.strip_suffix("</>的线索")?;
    if !points.bytes().all(|byte| byte.is_ascii_digit()) || name.is_empty() {
        return None;
    }
    let threshold = points.parse::<i64>().ok()?.checked_mul(MOOD_AP_PER_POINT)?;
    let clues = package.root(CLUE_TABLE)?;
    let mut matches = clues.records("Clues").filter(|row| row.str("ClueName") == Some(name));
    let faction = matches.next()?.nonempty_str("ClueType")?;
    (threshold > 0 && matches.all(|row| row.str("ClueType") == Some(faction)))
        .then_some((faction, threshold))
}

#[derive(Deserialize, Serialize)]
struct SoloRun {
    members: Vec<i64>,
    inst: i64,
    faction: String,
    warmup_start: Option<i64>,
    through: i64,
    consumed: f64,
}

struct SoloConsumption {
    run: SoloRun,
    threshold_ap: i64,
    ap: f64,
    ap_at: f64,
    scale: f64,
}

impl SoloConsumption {
    pub(super) fn load(
        state: &mut PlayerState,
        package: &Package,
        slot: &str,
        enabled_at: i64,
        previous: Option<SoloRun>,
    ) -> Option<Self> {
        let members: Vec<_> = room_members(state, slot).collect();
        let mut sole = None;
        for &inst in &members {
            let key = inst.to_string();
            if state
                .get_f64(&["building", "chars", &key, "ap"])
                .unwrap_or(1.0)
                > 0.0
            {
                if sole.replace(inst).is_some() {
                    return None;
                }
            }
        }
        let inst = sole?;
        let key = inst.to_string();
        let operator = Operator::read(state, &key)?;
        let buffs = operator.buffs(package, "MEETING", false);
        let mut rules = buffs.iter().filter(|buff| buff.family().is("meet_spd&condChar_mustget"));
        let (faction, threshold_ap) = solo_clue_rule(package, rules.next()?)?;
        if !rules.all(|buff| solo_clue_rule(package, buff) == Some((faction, threshold_ap))) {
            return None;
        }
        let base = ["building", "chars", key.as_str()];
        let ap = state.get_f64(&[base[0], base[1], base[2], "ap"])?;
        let ap_at = state.get_f64(&[base[0], base[1], base[2], "lastApAddTime"])?;
        let scale = state
            .get_f64(&[base[0], base[1], base[2], "changeScale"])
            .unwrap_or(0.0);
        if scale > 0.0 {
            return None;
        }
        let warmup_start = if state
            .get_str(&[base[0], base[1], base[2], "warmupSlot"])
            .as_deref()
            == Some(slot)
        {
            state
                .get_i64(&[base[0], base[1], base[2], "warmupTs"])
                .zip(state.get_i64(&[base[0], base[1], base[2], "warmupSec"]))
                .map(|(ts, sec)| ts.saturating_sub(sec.max(0)))
        } else {
            None
        };
        let previous = previous.filter(|run| {
            run.members == members
                && run.inst == inst
                && run.faction == faction
                && run
                    .warmup_start
                    .zip(warmup_start)
                    .is_none_or(|(old, new)| old == new)
        });
        let cursor = crate::accrue::building_clock(state).unwrap_or(enabled_at);
        let through = previous
            .as_ref()
            .map_or(cursor, |run| run.through.max(cursor))
            .max(enabled_at)
            .max(warmup_start.unwrap_or(enabled_at));
        let run = SoloRun {
            members,
            inst,
            faction: faction.to_owned(),
            warmup_start,
            through,
            consumed: previous.map_or(0.0, |run| run.consumed),
        };
        Some(Self {
            run,
            threshold_ap,
            ap,
            ap_at,
            scale,
        })
    }

    fn ap_at(&self, time: i64) -> f64 {
        let elapsed = time as f64 - self.ap_at;
        if elapsed <= 0.0 || self.scale == 0.0 {
            self.ap
        } else {
            (self.ap + elapsed * self.scale).clamp(0.0, MAX_AP as f64)
        }
    }
}

#[derive(Deserialize, Serialize)]
struct PendingGuarantee {
    faction: String,
    /// 已被某一条满库滞留线索锁定；未锁定的保底不能用于先前完成的线索。
    held: bool,
}

pub(super) struct GuaranteeAccrual {
    solo: Option<SoloConsumption>,
    pending: Option<PendingGuarantee>,
}

impl GuaranteeAccrual {
    pub(super) fn load(
        state: &mut PlayerState,
        package: &Package,
        slot: &str,
        enabled_at: i64,
    ) -> RuleResult<Self> {
        let previous = ext_read(state, &["clue", "guaranteeRun", slot])?;
        Ok(Self {
            solo: SoloConsumption::load(state, package, slot, enabled_at, previous),
            pending: ext_read(state, &["clue", "guaranteePending", slot])?,
        })
    }

    pub(super) fn accrue_to(&mut self, now: i64) {
        let Some(solo) = &mut self.solo else { return };
        if now <= solo.run.through {
            return;
        }
        let after = solo.ap_at(now);
        if self.pending.is_none() {
            solo.run.consumed += (solo.ap_at(solo.run.through) - after).max(0.0);
            if solo.run.consumed > solo.threshold_ap as f64 {
                self.pending = Some(PendingGuarantee {
                    faction: solo.run.faction.clone(),
                    held: false,
                });
                solo.run.consumed = 0.0;
            }
        }
        solo.run.through = now;
        if after <= 0.0 {
            self.solo = None;
        }
    }

    pub(super) fn finish_clue(&mut self, already_held: bool, full: bool) -> Option<String> {
        let pending = self
            .pending
            .as_mut()
            .filter(|pending| pending.held == already_held)?;
        if full {
            pending.held = true;
            Some(pending.faction.clone())
        } else {
            self.pending.take().map(|pending| pending.faction)
        }
    }

    pub(super) fn store(self, state: &mut PlayerState, slot: &str) -> RuleResult<bool> {
        let run_path = ["clue", "guaranteeRun", slot];
        let run_changed = match self.solo.filter(|solo| solo.run.consumed > 0.0) {
            Some(solo) => ext_write(state, &run_path, &solo.run)?,
            None => ext_remove(state, &run_path)?,
        };
        let pending_path = ["clue", "guaranteePending", slot];
        let pending_changed = match self.pending {
            Some(pending) => ext_write(state, &pending_path, &pending)?,
            None => ext_remove(state, &pending_path)?,
        };
        Ok(run_changed || pending_changed)
    }
}
