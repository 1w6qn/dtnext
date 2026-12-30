use super::conditions::{units, View};
use super::production::Specials;
use super::{amount, array, text, Plan, Room};
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
pub(super) struct Global {
    effects: BTreeMap<(&'static str, &'static str), f64>,
    order_limit: f64,
    targeted_limit: f64,
}

impl Global {
    fn get(&self, kind: &str, product: &str) -> f64 {
        self.effects
            .get(&(kind, product))
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn work_recovery(&self) -> f64 {
        self.get("global-work-morale-recovery", "")
    }

    pub(super) fn dorm_recovery(&self) -> f64 {
        self.get("global-dorm-recovery", "")
    }

    pub(super) fn score(&self) -> f64 {
        self.effects
            .iter()
            .map(|(&(kind, _), &value)| {
                value
                    * match kind {
                        "global-manufacture-efficiency"
                        | "global-trading-efficiency"
                        | "global-dorm-recovery" => 1.0,
                        "cc-morale-recovery" => 2.0,
                        "cc-morale-cost" => -2.0,
                        "global-meeting-speed" | "global-hire-speed" => 0.2,
                        _ => 0.0,
                    }
            })
            .sum()
    }
}

#[derive(Default)]
pub(super) struct Evaluation {
    pub efficiency: f64,
    pub multiplier: f64,
    pub order_limit: f64,
    pub morale: f64,
    pub immune: HashSet<usize>,
    pub special: Specials,
}

impl Plan {
    fn stationed(&self, kind: &'static str) -> impl Iterator<Item = usize> + '_ {
        self.rooms
            .iter()
            .zip(&self.assignments)
            .filter(move |(r, _)| r.kind == kind)
            .flat_map(|(_, staff)| staff.iter().copied())
    }

    pub(super) fn control(&self, room: &Room, staff: &[usize], complete: bool) -> Global {
        let mut global = Global::default();
        let view = View::new(self, room, staff, complete);
        for &id in staff {
            let op = &self.roster[id];
            if op.mood() <= 0.0 {
                continue;
            }
            for &(key, buff) in &op.buffs {
                let targeted =
                    matches!(key, "control_meeting&ord[000]" | "control_meeting&ord[001]");
                if complete && targeted {
                    global.targeted_limit += if key.ends_with("[001]") { 2.0 } else { 1.0 };
                }
                if complete && key == "control_tra_limit&spd[000]" {
                    let count = self
                        .stationed("TRADING")
                        .filter(|&i| self.roster[i].meta["nationId"] == "kjerag")
                        .count();
                    global.order_limit = 6.0 * count as f64;
                }
                for effect in array(&buff["effects"]) {
                    let kind = text(&effect["type"]);
                    if !kind.starts_with("global-") && !kind.starts_with("cc-") {
                        continue;
                    }
                    if complete
                        && targeted
                        && kind == "global-meeting-speed"
                        && !self
                            .stationed("MEETING")
                            .any(|i| self.roster[i].id == "char_4087_ines")
                    {
                        continue;
                    }
                    let value = amount(&effect["value"]) * view.multiplier(id, effect);
                    if value != 0.0 {
                        global
                            .effects
                            .entry((kind, text(&effect["product"])))
                            .and_modify(|v| *v = v.max(value))
                            .or_insert(value);
                    }
                }
            }
        }
        global
    }

    fn targeted_bonus(&self, room: &Room, staff: &[usize]) -> f64 {
        let mut bonus = 0.0;
        for (origin, members) in self.rooms.iter().zip(&self.assignments) {
            for &owner in members {
                for &(_, buff) in &self.roster[owner].buffs {
                    if buff["room"] != origin.kind {
                        continue;
                    }
                    for effect in array(&buff["effects"]) {
                        if effect["type"] == "targeted-room-buff"
                            && effect["targetFacility"] == room.kind
                            && staff.iter().any(|&i| {
                                self.roster[i].meta["name"] == effect["targetOperatorName"]
                            })
                        {
                            let view = View::new(self, origin, members, true);
                            bonus += amount(&effect["value"]) * view.multiplier(owner, effect);
                        }
                    }
                }
            }
        }
        bonus
    }

    fn gold_lines(&self, staff: &[usize], complete: bool) -> f64 {
        if !complete {
            return 0.0;
        }
        let base = self
            .rooms
            .iter()
            .filter(|r| r.kind == "MANUFACTURE" && r.product == "F_GOLD")
            .count();
        let mut lines = base;
        for &id in staff {
            if self.roster[id].mood() <= 0.0 {
                continue;
            }
            for &(key, _) in &self.roster[id].buffs {
                lines += match key {
                    "trade_ord_line_gold[000]" => (base / 4) * 2,
                    "trade_ord_line_gold[010]" => (base / 2) * 2,
                    "trade_ord_line_durin[010]" => self
                        .assignments
                        .iter()
                        .flatten()
                        .filter(|&&i| {
                            matches!(
                                self.roster[i].id.as_str(),
                                "char_151_myrtle"
                                    | "char_4041_chnut"
                                    | "char_4054_malist"
                                    | "char_4164_tecno"
                                    | "char_501_durin"
                            )
                        })
                        .count()
                        .min(4),
                    _ => 0,
                };
            }
        }
        lines as f64
    }

    pub(super) fn evaluate(&self, room: &Room, staff: &[usize], complete: bool) -> Evaluation {
        let trainer;
        let staff = if let Some(active) = room.training {
            trainer = room.trainer.filter(|id| active && staff.contains(id));
            trainer.as_slice()
        } else {
            staff
        };
        let mut result = Evaluation::default();
        let active = || {
            staff
                .iter()
                .copied()
                .filter(|&id| self.roster[id].mood() > 0.0)
        };
        let mut view = View::new(self, room, staff, complete);
        view.lines = Some(self.gold_lines(staff, complete));
        if room.kind == "TRADING" {
            if complete
                && staff
                    .iter()
                    .any(|&i| self.roster[i].id == "char_4088_hodrer")
            {
                view.order_limit_bonus = self.global.targeted_limit;
            }
            for id in active() {
                for effect in self.roster[id]
                    .effects()
                    .filter(|e| e["type"] == "trading-order-limit")
                {
                    view.order_limit_bonus +=
                        amount(&effect["value"]) * view.multiplier(id, effect);
                }
            }
            let phase = &self.skills["constants"]["trading"]["phases"][room.level - 1];
            result.order_limit =
                amount(&phase["orderLimit"]) + view.order_limit_bonus + self.global.order_limit;
        }
        let mut contributions = Vec::new();
        let mut scaled = Vec::new();
        let mut overrides = HashSet::new();
        let speed = match room.kind {
            "MANUFACTURE" => "manufacture-efficiency",
            "TRADING" => "trading-efficiency",
            "POWER" => "power-charge",
            "MEETING" => "meeting-speed",
            "HIRE" => "hire-speed",
            "TRAINING" => "training-speed",
            _ => "",
        };
        for id in active() {
            for &(_, buff) in &self.roster[id].buffs {
                for e in array(&buff["effects"]) {
                    let kind = text(&e["type"]);
                    let condition = &e["condition"];
                    let facility = matches!(
                        text(&condition["kind"]),
                        "facilityCount"
                            | "productLines"
                            | "productKinds"
                            | "facilityWithCount"
                            | "dormLevel"
                    );
                    if kind == speed {
                        if !e["product"].is_null() && e["product"] != room.product {
                            continue;
                        }
                        if condition["kind"] == "roomOtherEfficiency" {
                            scaled.push((id, e));
                            continue;
                        }
                        let value = e["ramp"]["startPct"]
                            .as_f64()
                            .unwrap_or_else(|| amount(&e["value"]));
                        contributions.push((id, facility, false, value * view.multiplier(id, e)));
                    } else if kind == "morale-per-hour" && buff["room"] == room.kind {
                        contributions.push((
                            id,
                            facility,
                            true,
                            amount(&e["value"]) * view.multiplier(id, e),
                        ));
                    } else if kind == "override-zero-room" {
                        overrides.insert(id);
                    } else if kind == "mood-immunity"
                        && buff["room"] == room.kind
                        && view.multiplier(id, e) > 0.0
                    {
                        if e["affects"] == "room" {
                            result.immune.extend(
                                staff
                                    .iter()
                                    .copied()
                                    .filter(|&i| self.roster[i].matches(&e["filter"])),
                            );
                        } else {
                            result.immune.insert(id);
                        }
                    } else if kind == "special-order"
                        && room.kind == "TRADING"
                        && view.multiplier(id, e) > 0.0
                    {
                        let special = &mut result.special;
                        match text(&e["specialOrder"]) {
                            "pepe" => special.pepe = true,
                            "closure" => special.closure = true,
                            "u-official" => special.official = true,
                            "proviso" => special.proviso = true,
                            "proviso-gold" => {
                                special.extra_gold = special.extra_gold.max(amount(&e["value"]))
                            }
                            "tequila" => special.tequila = special.tequila.max(amount(&e["value"])),
                            _ => {}
                        }
                    }
                }
            }
        }
        for (owner, effect) in scaled {
            let other: f64 = contributions
                .iter()
                .filter(|&&(id, facility, mood, _)| id != owner && !facility && !mood)
                .map(|c| c.3)
                .sum();
            contributions.push((
                owner,
                false,
                false,
                amount(&effect["value"]) * units(other, &effect["condition"]),
            ));
        }
        for (owner, facility, mood, value) in contributions {
            if overrides.is_empty() || overrides.contains(&owner) || facility {
                if mood {
                    result.morale += value;
                } else {
                    result.efficiency += value;
                }
            }
        }
        if complete {
            result.efficiency += self.targeted_bonus(room, staff);
        }
        let global = &self.global;
        result.efficiency += match room.kind {
            "MANUFACTURE" => {
                global.get("global-manufacture-efficiency", "")
                    + global.get("global-manufacture-efficiency", &room.product)
            }
            "TRADING" => global.get("global-trading-efficiency", ""),
            "MEETING" => global.get("global-meeting-speed", ""),
            "HIRE" => global.get("global-hire-speed", ""),
            "TRAINING" => global.get("global-training-speed", ""),
            "CONTROL" => {
                result.morale +=
                    global.get("cc-morale-cost", "") - global.get("cc-morale-recovery", "");
                0.0
            }
            _ => 0.0,
        };
        let base = |key: &str| amount(&self.skills["constants"][key]["basicSpeedBuff"]);
        let bonus = match room.kind {
            "MANUFACTURE" => base("manufact") * active().count() as f64,
            "TRADING" => base("trading") * active().count() as f64,
            "MEETING" => base("meeting"),
            "HIRE" => base("hire"),
            "TRAINING" if room.training.is_none() || !staff.is_empty() => base("training"),
            _ => 0.0,
        };
        result.efficiency = (result.efficiency * 10_000.0).round() / 10_000.0;
        result.multiplier =
            ((1.0 + bonus + result.efficiency / 100.0) * 1_000_000.0).round() / 1_000_000.0;
        result
    }
}
