use super::{amount, Plan};
use serde_json::Value;

const MAX_HOURS: f64 = 168.0;
const MAX_EVENTS: usize = 200;
const TIME_EPSILON: f64 = 1e-9;
const THRESHOLD_EPSILON: f64 = 1e-6;

#[derive(Clone, Copy)]
enum Duty {
    Standby,
    Fixed,
    Rest(f64),
    Work(f64),
}

struct WorkHours {
    elapsed: f64,
    next_midnight: f64,
    limit: Option<f64>,
    today: Vec<f64>,
    total: Vec<f64>,
}

impl WorkHours {
    fn new(start_hour: f64, limit: Option<f64>, operators: usize) -> Self {
        Self {
            elapsed: 0.0,
            next_midnight: 24.0 - start_hour,
            limit,
            today: vec![0.0; operators],
            total: vec![0.0; operators],
        }
    }

    fn at_limit(&self, id: usize) -> bool {
        self.limit
            .is_some_and(|limit| self.today[id] >= limit - THRESHOLD_EPSILON)
    }

    fn until_limit(&self, id: usize) -> f64 {
        let Some(limit) = self.limit else {
            return f64::INFINITY;
        };
        let remaining = limit - self.today[id];
        let midnight = self.next_midnight - self.elapsed;
        if remaining < midnight - TIME_EPSILON {
            remaining
        } else if limit < 24.0 - TIME_EPSILON {
            midnight + limit
        } else {
            f64::INFINITY
        }
    }

    fn advance(&mut self, plan: &mut Plan, duties: &[Duty], hours: f64) {
        self.elapsed += hours;
        let mut today = hours;
        // 恰好到零点时先清空昨日工时，心情和累计工时跨日保留。
        while self.elapsed >= self.next_midnight - TIME_EPSILON {
            self.today.fill(0.0);
            today = (self.elapsed - self.next_midnight).max(0.0);
            self.next_midnight += 24.0;
        }
        for (id, duty) in duties.iter().enumerate() {
            let delta = match *duty {
                Duty::Work(cost) => {
                    self.total[id] += hours;
                    if self.limit.is_some() {
                        self.today[id] += today;
                    }
                    -cost * hours
                }
                Duty::Rest(recovery) => recovery * hours,
                Duty::Standby | Duty::Fixed => continue,
            };
            let op = &mut plan.roster[id];
            op.morale = Some((op.mood() + delta).clamp(0.0, 24.0));
        }
    }
}

impl Plan {
    fn duties(&self) -> Vec<Duty> {
        let mut duties = vec![Duty::Standby; self.roster.len()];
        for (room, staff) in self.rooms.iter().zip(&self.assignments) {
            if staff.is_empty() {
                continue;
            }
            if !room.managed {
                for &id in staff {
                    duties[id] = Duty::Fixed;
                }
            } else if room.work() {
                let evaluation = self.evaluate(room, staff, true);
                let cost = self.work_cost(room, staff.len(), &evaluation);
                for &id in staff {
                    duties[id] = if room.locked.contains(&id) {
                        Duty::Fixed
                    } else if evaluation.immune.contains(&id) {
                        Duty::Work(0.0)
                    } else {
                        Duty::Work(cost)
                    };
                }
            } else {
                for (&id, recovery) in staff.iter().zip(self.dorm_recovery(room, staff)) {
                    duties[id] = Duty::Rest(recovery);
                }
            }
        }
        duties
    }

    fn next_shift(&self, duties: &[Duty], hours: &WorkHours) -> f64 {
        let mut next = f64::INFINITY;
        for (id, duty) in duties.iter().enumerate() {
            let Duty::Work(cost) = *duty else { continue };
            if cost > 0.0 {
                next = next.min((self.roster[id].mood() - self.threshold) / cost);
            }
            next = next.min(hours.until_limit(id));
        }
        next.max(0.0)
    }

    fn substitutes(&self, duties: &[Duty], hours: &WorkHours) -> Vec<usize> {
        let mut pool: Vec<_> = (0..self.roster.len())
            .filter(|&id| {
                matches!(duties[id], Duty::Standby | Duty::Rest(_))
                    && self.roster[id].mood() > self.threshold + THRESHOLD_EPSILON
                    && !hours.at_limit(id)
            })
            .collect();
        pool.sort_by(|&a, &b| {
            self.roster[b]
                .mood()
                .total_cmp(&self.roster[a].mood())
                .then_with(|| hours.today[a].total_cmp(&hours.today[b]))
                .then_with(|| hours.total[a].total_cmp(&hours.total[b]))
                .then_with(|| self.roster[a].id.cmp(&self.roster[b].id))
        });
        pool
    }

    fn replacement(
        &self,
        index: usize,
        position: usize,
        pool: &mut Vec<usize>,
        hours: &WorkHours,
    ) -> Option<usize> {
        let mut trial = self.assignments[index].clone();
        let mut best = None;
        let mut best_score = f64::NEG_INFINITY;
        for (i, &id) in pool.iter().take(12).enumerate() {
            trial[position] = id;
            let score = self.score(&self.rooms[index], &trial) + self.roster[id].mood() * 1e-3
                - hours.total[id] * 1e-4
                - hours.today[id] * 1e-3;
            if score > best_score + 1e-12 {
                best = Some(i);
                best_score = score;
            }
        }
        best.map(|i| pool.remove(i))
    }

    fn change_shift(&mut self, hours: &WorkHours, duties: &[Duty]) -> Vec<String> {
        let mut pool = self.substitutes(duties, hours);
        let dorms: Vec<_> = self
            .rooms
            .iter()
            .enumerate()
            .filter_map(|(i, room)| (room.managed && room.kind == "DORMITORY").then_some(i))
            .collect();
        let mut changes = Vec::new();
        for index in 0..self.rooms.len() {
            if !self.rooms[index].work() {
                continue;
            }
            let mut position = 0;
            while position < self.assignments[index].len() {
                let id = self.assignments[index][position];
                let low = self.roster[id].mood() <= self.threshold + THRESHOLD_EPSILON;
                let limited = hours.at_limit(id);
                if !matches!(duties[id], Duty::Work(_)) || !(low || limited) {
                    position += 1;
                    continue;
                }
                let reason = match (low, limited) {
                    (true, true) => "心情和每日工时均达限",
                    (false, true) => "达到每日工时上限",
                    _ => "达到心情阈值",
                };
                let mut change = format!(
                    "{} {}{}换下",
                    self.rooms[index].slot,
                    self.roster[id].name(),
                    reason
                );
                if let Some(next) = self.replacement(index, position, &mut pool, hours) {
                    self.assignments[index][position] = next;
                    position += 1;
                    let name = self.roster[next].name();
                    if let Some(&dorm) =
                        dorms.iter().find(|&&i| self.assignments[i].contains(&next))
                    {
                        self.assignments[dorm].retain(|&i| i != next);
                        change.push_str(&format!("，{name}从宿舍 {} 返岗", self.rooms[dorm].slot));
                    } else {
                        change.push_str(&format!("，{name}补位"));
                    }
                } else {
                    self.assignments[index].remove(position);
                    change.push_str("，缺少替补");
                }
                if let Some(&dorm) = dorms
                    .iter()
                    .find(|&&i| self.assignments[i].len() < self.rooms[i].capacity())
                {
                    self.assignments[dorm].push(id);
                    change.push_str(&format!("，换下者入住 {}", self.rooms[dorm].slot));
                } else {
                    change.push_str("，无床位，待命期间心情不恢复");
                }
                changes.push(change);
            }
        }
        changes
    }

    // 首班计划已独立生成，之后的换班只写入预览，不能产生待发送的动作。
    pub(super) fn timeline(mut self, schedule: &Value, now: i64, notes: &mut Vec<String>) {
        let config = &schedule["auto"];
        let Some(horizon_hours) = config.get("horizonHours") else {
            return;
        };
        let requested = amount(horizon_hours);
        if !horizon_hours.is_number() || requested < 0.0 {
            notes.push("horizonHours 须在 0..168，已跳过时间轴预览".into());
            return;
        }
        if requested == 0.0 {
            return;
        }
        let horizon = requested.min(MAX_HOURS);
        if requested > MAX_HOURS {
            notes.push(format!("horizonHours 超过上限，按 {MAX_HOURS} 小时预览"));
        }
        let limit = config["maxWorkHoursPerDay"]
            .as_f64()
            .filter(|&n| n > 0.0 && n <= 24.0);
        if config.get("maxWorkHoursPerDay").is_some() && limit.is_none() {
            notes.push("maxWorkHoursPerDay 须大于 0 且不超过 24，预览不限制每日工时".into());
        }
        let timezone = schedule["timezone"].as_f64().unwrap_or(8.0);
        let start = (now.rem_euclid(86400) as f64 / 3600.0 + timezone).rem_euclid(24.0);
        let mut hours = WorkHours::new(start, limit, self.roster.len());
        let mut events = Vec::new();
        while hours.elapsed < horizon - TIME_EPSILON {
            if events.len() == MAX_EVENTS {
                notes.push(format!(
                    "换班时间轴达到 {MAX_EVENTS} 次事件上限，已停止预览"
                ));
                break;
            }
            self.refresh();
            let duties = self.duties();
            let next = self.next_shift(&duties, &hours);
            if hours.elapsed + next > horizon + TIME_EPSILON {
                break;
            }
            hours.advance(&mut self, &duties, next);
            let changes = self.change_shift(&hours, &duties);
            if changes.is_empty() {
                break;
            }
            let elapsed = hours.elapsed;
            let minutes =
                (((start + elapsed) * 60.0 + TIME_EPSILON).floor() as i64).rem_euclid(1440);
            events.push(format!(
                "[换班预览] +{elapsed:.2}h（{:02}:{:02}）{}",
                minutes / 60,
                minutes % 60,
                changes.join("；")
            ));
        }
        let cap = limit.map_or_else(String::new, |n| format!("，每日工时上限 {n} 小时"));
        let summary = if events.is_empty() {
            "无需换班".into()
        } else {
            format!("预计换班 {} 次", events.len())
        };
        notes.push(format!(
            "换班时间轴预览覆盖未来 {horizon} 小时（UTC{timezone:+}{cap}），{summary}"
        ));
        notes.extend(events);
    }
}
