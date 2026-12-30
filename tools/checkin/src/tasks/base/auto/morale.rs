use super::conditions::View;
use super::evaluation::Evaluation;
use super::{amount, array, text, Plan, Room};

impl Plan {
    pub(super) fn work_cost(&self, room: &Room, count: usize, evaluation: &Evaluation) -> f64 {
        let base = room.phase["manpowerCost"]
            .as_f64()
            .filter(|&cost| cost > 0.0)
            .unwrap_or(100.0)
            / 100.0;
        let staffing = match (room.kind, count) {
            ("MANUFACTURE" | "TRADING", 2) => 0.05,
            ("MANUFACTURE" | "TRADING", 3) => 0.10,
            _ => 0.0,
        };
        let control = self
            .rooms
            .iter()
            .zip(&self.assignments)
            .find(|(r, _)| r.work() && r.kind == "CONTROL")
            .map_or(0, |(_, staff)| staff.len().min(5));
        let net = base - staffing - 0.05 * control as f64 + evaluation.morale
            - self.global.work_recovery();
        (net * 10_000.0).round().max(0.0) / 10_000.0
    }

    pub(super) fn dorm_recovery(&self, room: &Room, staff: &[usize]) -> Vec<f64> {
        let phases = array(&self.skills["constants"]["dorm"]["phases"]);
        let phase = phases.get(room.level - 1).or_else(|| phases.last());
        let recovery = phase
            .and_then(|p| p["manpowerRecover"].as_f64())
            .filter(|&value| value > 0.0)
            .map_or(1.5 + 0.1 * room.level as f64, |value| value / 100.0);
        let comfort = room
            .comfort
            .unwrap_or_else(|| phase.map_or(0.0, |p| amount(&p["decorationLimit"])));
        let base = ((recovery + comfort * 0.0004) * 10_000.0).round() / 10_000.0
            + self.global.dorm_recovery();
        let mut rates = vec![base; staff.len()];
        let mut targeted = vec![0.0_f64; staff.len()];
        let mut room_bonus = 0.0_f64;
        let mut shared = 0.0;
        let mut single = [(None, 0.0_f64); 2];
        let view = View::new(self, room, staff, true);
        for (i, &owner) in staff.iter().enumerate() {
            for effect in self.roster[owner].effects() {
                let kind = text(&effect["type"]);
                if !kind.starts_with("dorm-recovery-") {
                    continue;
                }
                let value = amount(&effect["value"]) * view.multiplier(owner, effect);
                match kind {
                    "dorm-recovery-self" => rates[i] += value,
                    "dorm-recovery-room" if effect["target"] == "room-average" => shared += value,
                    "dorm-recovery-room" => room_bonus = room_bonus.max(value),
                    "dorm-recovery-one" => {
                        let bonus = &mut single[usize::from(effect["target"] == "one-other")];
                        bonus.0.get_or_insert(owner);
                        bonus.1 = bonus.1.max(value);
                    }
                    "dorm-recovery-faction" | "dorm-recovery-low-morale" => {
                        for (j, &other) in staff.iter().enumerate() {
                            let op = &self.roster[other];
                            let applies = if kind == "dorm-recovery-faction" {
                                op.matches(&effect["filter"])
                            } else {
                                op.mood() < effect["moodBelow"].as_f64().unwrap_or(20.0)
                            };
                            if applies {
                                targeted[j] = targeted[j].max(value);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        for (rate, extra) in rates.iter_mut().zip(targeted) {
            *rate += room_bonus + shared / staff.len() as f64 + extra;
        }
        // 单体宿管优先帮助心情最低的室友，one-other 即使独居也不能给自己。
        for (kind, (owner, bonus)) in single.into_iter().enumerate() {
            let Some(owner) = owner else { continue };
            let target = staff
                .iter()
                .enumerate()
                .filter(|&(_, &id)| id != owner || (kind == 0 && staff.len() == 1))
                .min_by(|&(_, &a), &(_, &b)| {
                    self.roster[a]
                        .mood()
                        .total_cmp(&self.roster[b].mood())
                        .then_with(|| self.roster[a].id.cmp(&self.roster[b].id))
                });
            if let Some((i, _)) = target {
                rates[i] += bonus;
            }
        }
        rates
    }
}
