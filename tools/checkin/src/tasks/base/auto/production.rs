use super::evaluation::Evaluation;
use super::{amount, array, number, rows, text, Plan, Room};
use serde_json::Value;

fn split_rooms(total: usize, shares: &[(&'static str, f64)]) -> Vec<&'static str> {
    let mut weights: Vec<_> = shares
        .iter()
        .copied()
        .filter(|(_, weight)| *weight > 0.0)
        .collect();
    weights.sort_by(|a, b| b.1.total_cmp(&a.1));
    if total <= weights.len() || weights.is_empty() {
        return weights.into_iter().take(total).map(|s| s.0).collect();
    }
    // 每种正权重先保留一间，再按最大余数法分配余下的房间。
    let sum: f64 = weights.iter().map(|s| s.1).sum();
    let mut counts = vec![1; weights.len()];
    let mut fractions = Vec::new();
    for (index, (_, weight)) in weights.iter().enumerate() {
        let share = weight / sum * (total - weights.len()) as f64;
        counts[index] += share.floor() as usize;
        fractions.push((index, share.fract()));
    }
    fractions.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (i, _) in fractions
        .into_iter()
        .take(total - counts.iter().sum::<usize>())
    {
        counts[i] += 1;
    }
    weights
        .into_iter()
        .zip(counts)
        .flat_map(|((key, _), n)| std::iter::repeat(key).take(n))
        .collect()
}

#[derive(Default)]
pub(super) struct Specials {
    pub pepe: bool,
    pub closure: bool,
    pub official: bool,
    pub proviso: bool,
    pub extra_gold: f64,
    pub tequila: f64,
}

#[derive(Default)]
pub(super) struct Output {
    lmd: f64,
    exp: f64,
    gold: f64,
    orundum: f64,
    minutes: f64,
    pub rate: f64,
}

impl Output {
    pub(super) fn value(&self) -> f64 {
        self.lmd + 500.0 * self.gold + self.exp + 160.0 * self.orundum
    }

    fn trade(rarity: i64, special: &Specials) -> Self {
        if special.pepe {
            return Self {
                lmd: 1000.0,
                minutes: 270.0,
                ..Default::default()
            };
        }
        if special.closure {
            return Self {
                lmd: 1200.0,
                gold: -2.0,
                minutes: 144.0,
                ..Default::default()
            };
        }
        let distribution = match rarity {
            1 => [1.0, 0.0, 0.0],
            2 => [0.6, 0.4, 0.0],
            _ => [0.3, 0.5, 0.2],
        };
        let mut result = Self::default();
        for (index, probability) in distribution.into_iter().enumerate() {
            let mut gold = (index + 2) as f64;
            let mut bonus = 0.0;
            if special.official {
                gold = 2.0;
            } else if special.proviso && gold < 4.0 {
                gold += special.extra_gold.max(1.0);
            } else if gold > 3.0 {
                bonus = special.tequila;
            }
            result.gold -= probability * gold;
            result.lmd += probability * (500.0 * gold + bonus);
            result.minutes += probability * [144.0, 210.0, 276.0][index];
        }
        result
    }
}

impl Plan {
    pub(super) fn products(&mut self, config: &Value, notes: &mut Vec<String>) {
        let goal = match text(&config["goal"]) {
            "record" => "record",
            "orundum" => "orundum",
            "" | "gold" | "lmd" | "balanced" => "balanced",
            _ => {
                notes.push("未知排班目标，按 balanced 处理".into());
                "balanced"
            }
        };
        let weights = ["lmd", "record", "orundum"].map(|key| {
            config["ratio"].get(key).map_or(0.0, |v| {
                v.as_f64()
                    .or_else(|| text(v).trim().parse().ok())
                    .unwrap_or(f64::NAN)
            })
        });
        let [lmd, record, orundum] = weights;
        let use_ratio =
            weights.iter().all(|n| (0.0..=1000.0).contains(n)) && lmd + record + orundum > 0.0;
        if config.get("ratio").is_some() && !use_ratio {
            notes.push("产出配比须在 0..1000 且至少一项大于零，已忽略配比".into());
        }
        for kind in ["MANUFACTURE", "TRADING"] {
            let mut rooms: Vec<_> = self
                .rooms
                .iter_mut()
                .filter(|r| r.managed && r.kind == kind)
                .collect();
            let manufacture = kind == "MANUFACTURE";
            let diamond = if manufacture {
                "F_DIAMOND"
            } else {
                "O_DIAMOND"
            };
            if use_ratio {
                let targets = if manufacture {
                    split_rooms(
                        rooms.len(),
                        &[("F_GOLD", lmd), ("F_EXP", record), ("F_DIAMOND", orundum)],
                    )
                } else if lmd + orundum > 0.0 {
                    split_rooms(rooms.len(), &[("O_GOLD", lmd), ("O_DIAMOND", orundum)])
                } else {
                    vec!["O_GOLD"; rooms.len()]
                };
                if orundum > 0.0 && !targets.contains(&diamond) {
                    notes.push(format!("{kind} 房间不足，无法安排合成玉产线"));
                }
                if manufacture && record > 0.0 && !targets.contains(&"F_EXP") {
                    notes.push("制造站不足，无法安排经验产线".into());
                }
                if !manufacture && lmd > 0.0 && !targets.contains(&"O_GOLD") {
                    notes.push("贸易站不足，无法安排龙门币订单".into());
                }
                for (room, target) in rooms.iter_mut().zip(targets) {
                    room.product = target.into();
                }
            } else {
                let fallback = match (manufacture, goal) {
                    (_, "orundum") => diamond,
                    (true, "record") => "F_EXP",
                    (true, _) => "F_GOLD",
                    (false, _) => "O_GOLD",
                };
                for room in &mut rooms {
                    if !matches!(
                        room.product.as_str(),
                        "F_GOLD" | "F_EXP" | "F_DIAMOND" | "O_GOLD" | "O_DIAMOND"
                    ) {
                        room.product = fallback.into();
                    }
                }
                if goal == "orundum" && !rooms.iter().any(|room| room.product == diamond) {
                    if let Some(first) = rooms.first_mut() {
                        first.product = diamond.into();
                    }
                }
            }
            if manufacture {
                for room in rooms {
                    let formula = rows(&self.skills["formulas"]["manufacture"])
                        .filter(|(_, f)| f["formulaType"] == room.product)
                        .max_by_key(|(id, recipe)| {
                            let rock = array(&recipe["costs"])
                                .iter()
                                .any(|c| c["itemId"] == "30012");
                            (
                                rock,
                                number(&recipe["costPoint"]),
                                std::cmp::Reverse(id.parse::<u32>().unwrap_or_default()),
                            )
                        });
                    if let Some((id, _)) = formula {
                        room.formula = id.into();
                    } else {
                        notes.push(format!("{} 找不到 {} 的制造配方", room.slot, room.product));
                    }
                }
            }
        }
        if use_ratio {
            notes.push(format!(
                "按产出配比安排龙门币、作战记录、合成玉（{lmd}∶{record}∶{orundum}）"
            ));
        }
    }

    fn describe_change(&self, room: &Room, staff: &[usize]) -> Option<String> {
        let mut changes = Vec::new();
        let dorm = room.kind == "DORMITORY";
        for &id in &room.current {
            if staff.contains(&id) {
                continue;
            }
            let op = &self.roster[id];
            let reason = if dorm {
                "离开宿舍".into()
            } else if op.mood() < self.threshold {
                format!("心情 {} 低于 {}，换下", op.mood(), self.threshold)
            } else {
                "换下".into()
            };
            changes.push(format!("{} {reason}", op.name()));
        }
        let action = if dorm { "入住" } else { "补位" };
        for &id in staff {
            if !room.current.contains(&id) {
                changes.push(format!("{} {action}", self.roster[id].name()));
            }
        }
        (!changes.is_empty()).then(|| format!("[首班建议] {} {}", room.slot, changes.join("，")))
    }

    pub(super) fn output(&self, room: &Room, evaluation: &Evaluation) -> Output {
        let mut output = match room.kind {
            "MANUFACTURE" => {
                let formula = &self.skills["formulas"]["manufacture"][&room.formula];
                let mut output = Output {
                    minutes: amount(&formula["costPoint"]) / 60.0,
                    ..Default::default()
                };
                match room.product.as_str() {
                    "F_GOLD" => output.gold = 1.0,
                    "F_EXP" => {
                        output.exp =
                            amount(&self.skills["formulas"]["recordExp"][text(&formula["itemId"])])
                    }
                    _ => {}
                }
                output
            }
            "TRADING" if room.product == "O_DIAMOND" => Output {
                minutes: 120.0,
                orundum: 20.0,
                ..Default::default()
            },
            "TRADING" => {
                let phase = &self.skills["constants"]["trading"]["phases"][room.level - 1];
                Output::trade(number(&phase["orderRarity"]).max(1), &evaluation.special)
            }
            _ => return Output::default(),
        };
        if output.minutes > 0.0 {
            let multiplier = if evaluation.special.pepe && room.product == "O_GOLD" {
                1.0
            } else {
                evaluation.multiplier
            };
            output.rate = 60.0 / output.minutes * multiplier;
        }
        output
    }

    pub(super) fn forecast(
        &self,
        mode: &str,
        max_drones: f64,
        notes: &mut Vec<String>,
    ) -> Option<&Room> {
        let mut total = Output::default();
        let mut best = None;
        let mut best_score = f64::NEG_INFINITY;
        let mut drone_speed = 1.0;
        let mut changes = 0;
        let mut soon = None;
        for (room, staff) in self.rooms.iter().zip(&self.assignments) {
            if !room.managed {
                continue;
            }
            if let Some(change) = self.describe_change(room, staff) {
                changes += 1;
                notes.push(change);
            }
            if staff.is_empty() || !room.work() {
                continue;
            }
            let evaluation = self.evaluate(room, staff, true);
            let cost = self.work_cost(room, staff.len(), &evaluation);
            for &i in staff {
                let Some(mood) = self.roster[i].morale else {
                    continue;
                };
                if cost <= 0.0
                    || mood <= 0.0
                    || evaluation.immune.contains(&i)
                    || room.locked.contains(&i)
                {
                    continue;
                }
                let hours = ((mood - self.threshold) / cost * 100.0).round().max(0.0) / 100.0;
                if hours < 6.0 && soon.map_or(true, |(_, old)| hours < old) {
                    soon = Some((i, hours));
                }
            }
            if room.kind == "POWER" {
                drone_speed += self.skills["constants"]["power"]["basicSpeedBuff"]
                    .as_f64()
                    .filter(|&value| value != 0.0)
                    .unwrap_or(0.05)
                    + evaluation.efficiency / 100.0;
            }
            let output = self.output(room, &evaluation);
            if output.minutes <= 0.0 {
                continue;
            }
            let day = output.rate * 24.0;
            let factor = if evaluation.order_limit > 0.0 && day > evaluation.order_limit {
                notes.push(format!(
                    "{} 预计每日订单超过上限，按 {} 单折算",
                    room.slot, evaluation.order_limit
                ));
                evaluation.order_limit / day
            } else {
                1.0
            };
            total.gold += output.gold * day * factor;
            total.exp += output.exp * day * factor;
            total.lmd += output.lmd * day * factor;
            total.orundum += output.orundum * day * factor;
            let score = match mode {
                "trading" if room.kind == "TRADING" => {
                    if room.product == "O_GOLD" {
                        1.0
                    } else {
                        0.0
                    }
                }
                "manufacture" if room.kind == "MANUFACTURE" => 1.0,
                "trading" | "manufacture" | "off" => continue,
                _ => output.value() * 3.0 / output.minutes,
            };
            if score > best_score {
                best_score = score;
                best = Some((room, output, factor));
            }
        }
        let cap = if max_drones > 0.0 {
            max_drones.floor()
        } else {
            235.0
        };
        let count = if mode == "off" {
            0.0
        } else {
            (240.0 * drone_speed).min(cap)
        };
        if let Some((_, output, factor)) = &best {
            let units = count * 3.0 / output.minutes * factor;
            total.gold += output.gold * units;
            total.exp += output.exp * units;
            total.lmd += output.lmd * units;
            total.orundum += output.orundum * units;
        } else if mode != "off" {
            notes.push("没有符合无人机投放条件的房间".into());
        }
        notes.push(format!(
            "自动排班建议调整 {changes} 个房间，预计每日龙门币 {:.0}、经验 {:.0}、赤金净 {:.1}、合成玉 {:.0}、无人机 {:.0}",
            total.lmd, total.exp, total.gold, total.orundum, count
        ));
        if changes == 0 {
            notes.push("当前进驻已符合推荐方案，本次无需换班".into());
        }
        if let Some((id, hours)) = soon {
            let name = self.roster[id].name();
            notes.push(format!("{name} 约 {hours:.1} 小时后跌破心情阈值"));
        }
        best.map(|(r, _, _)| r)
    }
}
