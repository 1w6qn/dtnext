use super::opening::{Opening, Roster};
use super::{
    buff_group_key, character_name, count_based, description_term_id, dorm_level_total,
    gold_line_value, keyword_after, order_state_speed_value, parse_percent_values,
    resource_scaled_bonus, station_scaled_bonus, term_member_names, trade_limit_speed_value,
    ActiveBuff, Crew, HashSet, Package, Trader, ROOM_SPEEDS,
};
use crate::resource_points::ProductionCeiling;
use crate::trading::{named_order_limit, static_order_limit};

struct Skills<'a> {
    package: &'a Package,
    production: &'a ProductionCeiling<'a>,
    roster: &'a Roster,
    conditions: Vec<(Vec<String>, bool)>,
    retain: bool,
}

impl Skills<'_> {
    fn trader<'a>(&mut self, id: &str, buffs: &'a [ActiveBuff], level: i64) -> Option<Trader<'a>> {
        let mut worker = Trader::default();
        for b in &self.roster.central {
            if let Some((name, value)) = named_order_limit(b) {
                if character_name(self.package, id) == Some(name) {
                    worker.limit += value.max(0);
                }
            } else if crate::mood::matches_described_faction(self.package, id, &b.description) {
                worker.limit += crate::mood::control_trade_limit(b);
            }
        }
        let mut groups = HashSet::new();
        for b in buffs {
            let group = buff_group_key(&b.buff_id);
            if !groups.insert(group) {
                return None;
            }
            let delta = static_order_limit(b, level).unwrap_or(0);
            worker.limit += delta.max(0);
            worker.penalty += delta.min(0);
            if !ROOM_SPEEDS[1].2.iter().any(|p| group.starts_with(p)) {
                continue;
            }
            let speed = self.speed(&mut worker, b, group)?;
            worker.speed += speed;
        }
        Some(worker)
    }

    fn speed<'a>(
        &mut self,
        worker: &mut Trader<'a>,
        b: &'a ActiveBuff,
        group: &str,
    ) -> Option<f64> {
        let desc = b.description.as_str();
        let p = parse_percent_values(desc);
        let positive = || p.iter().copied().filter(|v| *v > 0.0).sum::<f64>();
        Some(match group {
            "trade_ord_limit_count" => {
                worker.count = order_state_speed_value(&b.buff_id, desc, 1, 1)?;
                0.0
            }
            "trade_ord_limit_diff" => {
                worker.diff = order_state_speed_value(&b.buff_id, desc, 0, 1)?;
                0.0
            }
            "trade_ord_spd_variable3" => {
                worker.variable = Some(b);
                0.0
            }
            "trade_ord_spd_variable2" => {
                if p.iter().any(|&v| v < 0.0) {
                    return None;
                }
                station_scaled_bonus(desc, f64::MAX)?
            }
            "trade_ord_line_durin" | "trade_ord_line_gold" | "trade_ord_spd&gold" => {
                if p.iter().any(|&v| v < 0.0) {
                    return None;
                }
                gold_line_value(desc, self.roster.gold)
            }
            "trade_ord_spd&dorm&lv" => {
                p.first()?.max(0.0) * dorm_level_total(self.production.slots) as f64
            }
            "trade_ord_spd&limit&bd" | "trade_ord_spd_bd_n2" => {
                if p.iter().any(|&v| v < 0.0) {
                    return None;
                }
                resource_scaled_bonus(desc, &self.production.pool, true)?
            }
            "trade_ord_spd&share" => p.first()?.max(0.0) * 2.0,
            "trade_ord_spd&limit_tag" | "trade_ord_spd_par" if p.len() == 1 => {
                if worker.tag.is_some() {
                    return None;
                }
                worker.tag = Some((self.conditions.len(), p[0].max(0.0)));
                self.conditions.push((
                    term_member_names(self.package, &description_term_id(desc)?),
                    false,
                ));
                0.0
            }
            "trade_ord_spd&multiPar" => {
                // 具名联动逐个解析同站姓名，失败时整站保留前一班投影。
                let names = term_member_names(self.package, "cc.angel");
                if b.buff_id != "trade_ord_spd&multiPar[100]"
                    || !names.iter().any(|s| s == "能天使")
                    || p.len() != 2
                {
                    return None;
                }
                self.retain |= self.roster.unknown;
                if worker.partner.is_some() {
                    return None;
                }
                worker.partner = Some((self.conditions.len(), p[1].max(0.0)));
                self.conditions.push((names, false));
                p[0].max(0.0)
            }
            "trade_ord_spd&cost_P" => {
                // 姓名无法解析时，条件投影可能退回直接百分比。
                if worker.partner.is_some() {
                    return None;
                }
                worker.partner = Some((self.conditions.len(), positive()));
                self.conditions
                    .push((vec![keyword_after(desc, "当与")?.to_owned()], true));
                0.0
            }
            "trade_ord_spd"
            | "trade_ord_spd&cost"
            | "trade_ord_spd&limit"
            | "trade_ord_spd&par"
            | "trade_ord_spd&wt"
            | "trade_ord_spd_ext"
                if !count_based(desc) =>
            {
                positive()
            }
            _ => return None,
        })
    }
}

impl Roster {
    pub(super) fn crew<'a>(
        &'a self,
        package: &Package,
        production: &ProductionCeiling<'_>,
        opening: &Opening,
        holder: i64,
        limit: i64,
    ) -> Option<Crew<'a>> {
        let mut skills = Skills {
            package,
            production,
            roster: self,
            conditions: Vec::new(),
            retain: false,
        };
        let mut workers = Vec::new();
        for (inst, id, buffs) in &self.members {
            if opening.fixed.contains(inst) {
                continue;
            }
            let worker = skills.trader(id, buffs, opening.level)?;
            workers.push((*inst, id, worker));
        }
        let Skills {
            conditions, retain, ..
        } = skills;
        let mut crew = Crew {
            retain,
            ..Crew::default()
        };
        for (inst, id, mut worker) in workers {
            let name = character_name(package, id);
            worker.matches = conditions
                .iter()
                .map(|(names, fallback)| name.map_or(*fallback, |n| names.iter().any(|s| s == n)))
                .collect();
            crew.record_member(inst, holder, limit, worker)?;
        }
        // 空位也按满员给基础加成。能沿用旧投影时，来源班次可没有长单持有人。
        crew.seats.extend((0..3).map(|_| {
            (
                false,
                Trader {
                    matches: vec![false; conditions.len()],
                    ..Trader::default()
                },
            )
        }));
        Some(crew)
    }
}

impl<'a> Crew<'a> {
    fn record_member(
        &mut self,
        inst: i64,
        holder: i64,
        limit: i64,
        worker: Trader<'a>,
    ) -> Option<()> {
        let stock_coeff = worker.count.max(worker.diff).max(0.0);
        let mut fixed = worker.speed.max(0.0)
            + worker.tag.map_or(0.0, |(_, v)| v.max(0.0) * 3.0)
            + worker.partner.map_or(0.0, |(_, v)| v.max(0.0));
        if let Some(variable) = worker.variable {
            fixed +=
                trade_limit_speed_value(&variable.buff_id, &variable.description, limit)?.max(0.0);
        }
        let individual = fixed + stock_coeff * (2 * limit) as f64;
        self.members
            .insert(inst, (individual * 10000.0 + 0.5).ceil() as i64);
        self.member_stock.insert(
            inst,
            [
                (fixed * 10000.0 + 0.5).ceil() as i64,
                (stock_coeff * 10000.0).ceil() as i64,
            ],
        );
        if inst == holder
            || worker.tag.is_some()
            || worker.partner.is_some()
            || worker.matches.contains(&true)
            || worker.limit > 0
            || worker.speed > 0.0
            || worker.variable.is_some()
            || worker.count > 0.0
            || worker.diff > 0.0
        {
            self.seats.push((inst == holder, worker));
        }
        Some(())
    }
}
