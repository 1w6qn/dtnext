//! 固定设施和养成的瞬时生产上界。资源池限定已核对的内容包，遇到未覆盖的技能退回仓容界。
use dtnext_rules_core::tables::BUILDING_TABLE;
use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// Combine independently permissible opening, stale and fresh rooms. An
/// opening projection can coexist with a successful fresh projection; the
/// maximum of "all opening" and "all fresh" does not bound that mixture.
fn mixed_opening_rate(fresh: &[i64], opening: &[i64], stale: usize, single: i64, rooms: usize) -> i64 {
    let mut best = 0_i64;
    let mut opening_sum = 0_i64;
    for old in 0..=rooms {
        for kept in 0..=stale.min(rooms - old) {
            best = best.max(opening_sum.saturating_add(fresh[rooms - old - kept])
                .saturating_add(single.saturating_mul(kept as i64)));
        }
        if old < rooms { opening_sum = opening_sum.saturating_add(opening[old]); }
    }
    best.min(single.saturating_mul(rooms as i64))
}

/// Optimistic rate ingredients for a first Gold shift. No current team is
/// required to reach these rates; they only rule out lower-performing cases.
pub struct GoldCrewBound {
    pub prior_peak: i64,
    pub base: i64,
    pub ordinary_control: i64,
    pub hunt_control: i64,
    pub hunt_per: i64,
    pub hunt_cap: i64,
    pub hunt_holder: i64,
    /// (worker ID, nonnegative fresh upper contribution, hunter membership).
    pub workers: Vec<(i64, i64, bool)>,
}

pub struct ManufactureSpeedCeiling {
    /// 包含基础工时，按万分之一生产点/秒向上取整。
    pub total_rate: i64,
    pub single_rate: i64,
    /// 下标为同时生产赤金的站数。允许保留站沿用其他配方的历史峰值。
    pub gold_rates: Vec<i64>,
    /// 下标为同时生产作战记录的站数，使用对应配方实际认可的技能。
    pub experience_rates: Vec<i64>,
    pub mixed_supports: Vec<super::MixedManufactureRate>,
    pub retained_rooms: usize,
    pub occupancy_bound_sources: usize,
    pub opening_team_base: i64,
    pub opening_member_rates: BTreeMap<i64, Option<i64>>,
    pub opening_gold_crews: Option<GoldCrewBound>,
    pub control: Vec<i64>,
    pub control_gold: Vec<i64>,
    pub production: Vec<i64>,
    pub automation: Vec<i64>,
}

fn mood_capacity_can_keep_old(group: &str, description: &str) -> bool {
    group == "manu_prod_spd_addition&cost" && number_after(description, "仓库容量").is_none()
}

// 两种落差效果共享同一条心情。阈值和步长为整数，各整数点及开区间各取一次。
fn mood_peak(buffs: &[ActiveBuff]) -> Option<f64> {
    let mut peak = 0.0_f64;
    for half in 0..=2 * MAX_AP / crate::mood::MOOD_AP_PER_POINT {
        let drop = half as f64 * 0.5;
        let mut value = 0.0;
        for b in buffs {
            let desc = &b.description;
            match buff_group_key(&b.buff_id) {
                "manu_prod_spd_reduce" => {
                    let step = number_after(desc, "每有")?.max(1) as f64;
                    let p = parse_percent_values(desc);
                    value += (*p.first()? + (drop / step).floor() * p.get(1)?).max(0.0);
                }
                "manu_prod_spd_addition&cost" if drop > number_after(desc, "大于")? as f64 => {
                    value += parse_percent_values(desc).first()?.max(0.0);
                }
                _ => {}
            }
        }
        peak = peak.max(value);
    }
    Some(peak)
}

struct Context<'a> {
    package: &'a Package,
    workers: &'a [Vec<ActiveBuff>],
    pool: &'a HashMap<String, i64>,
    facilities: FacilityCounts,
    power_staff: &'a [&'a String],
    formulas: Vec<String>,
    max_duration: i64,
}

impl Context<'_> {
    // 先固定计数技能和转换技能所在站。此后每人的贡献只取决于他被派往哪一站，
    // 可以用各站已占席位作索引，逐人逆序更新，禁止同一人充当多个站的搭档。
    fn ordinary_frontier(
        &self,
        ids: &[i64],
        normal: &[(i64, f64)],
        abyss: &[(i64, f64)],
        rooms: usize,
    ) -> Option<Vec<Vec<f64>>> {
        let seats = self.facilities.members as usize;
        let radix = seats + 1;
        let stride: Vec<_> = (0..rooms).map(|i| radix.pow(i as u32)).collect();
        let states = radix.pow(rooms as u32);
        if states > 256 {
            return None;
        }
        let mut counters = Vec::new();
        let mut special = Vec::new();
        let mut others = Vec::new();
        let mut conversion = Vec::new();
        for &(inst, mut base) in normal {
            let index = ids.iter().position(|&id| id == inst)?;
            let mut fixed = false;
            for b in &self.workers[index] {
                if b.buff_id.starts_with("manu_skill_change") {
                    conversion.push(special.len());
                    fixed = true;
                }
                if buff_group_key(&b.buff_id) == "manu_skill_spd1" {
                    let (term, unit) = class_speed(&b.description)?;
                    let plain = skill_counts(self.package, self.workers, term, false)?;
                    let extended = skill_counts(self.package, self.workers, term, true)?;
                    base -= unit * largest_sum(extended.clone(), seats)? as f64;
                    counters.push((special.len(), unit, plain, extended));
                    fixed = true;
                }
            }
            if fixed {
                special.push((index, base.max(0.0)));
            } else {
                others.push((index, base));
            }
        }
        let assignments = (rooms + 1).checked_pow(special.len() as u32)?;
        if counters.is_empty() || assignments.checked_mul(states)? > 65536 {
            return None;
        }
        // 深海加成另算。只有其技能既不参与计数也不改变术语时，才能当作普通站的空位。
        let mut independent = true;
        for &(id, _) in abyss {
            let idx = ids.iter().position(|i| *i == id)?;
            independent &= !self.workers[idx].iter().any(|b| {
                b.buff_id.starts_with("manu_skill_change")
                    || buff_group_key(&b.buff_id) == "manu_skill_spd1"
            }) && counters.iter().all(|(_, _, _, v)| v[idx] == 0);
        }
        others.retain(|&(i, base)| base > 0.0 || counters.iter().any(|(_, _, _, v)| v[i] > 0));
        let mut best = vec![vec![0.0_f64; rooms * seats + 1]; rooms + 1];
        for mut code in 0..assignments {
            // 房间同质，按第一个特殊干员出现的次序编号。rooms 表示不参与。
            let mut assigned = Vec::new();
            let mut occupied = vec![0; rooms];
            let mut next = 0;
            for _ in &special {
                let r = code % (rooms + 1);
                code /= rooms + 1;
                if r != rooms {
                    if r > next || occupied[r] == seats {
                        break;
                    }
                    next = next.max(r + 1);
                    occupied[r] += 1;
                }
                assigned.push(r);
            }
            if assigned.len() != special.len() {
                continue;
            }
            let gain = |r: usize, i: usize, base: f64| {
                let converted = conversion.iter().any(|&j| assigned[j] == r);
                counters.iter().filter(|(j, ..)| assigned[*j] == r).fold(
                    base,
                    |sum, (_, unit, plain, extended)| {
                        sum + unit * (if converted { extended[i] } else { plain[i] }) as f64
                    },
                )
            };
            let mut dp = vec![f64::NEG_INFINITY; states];
            let start = occupied
                .iter()
                .zip(&stride)
                .map(|(x, y)| x * y)
                .sum::<usize>();
            dp[start] = special
                .iter()
                .zip(&assigned)
                .filter(|(_, r)| **r < rooms)
                .map(|(&(i, v), &r)| gain(r, i, v))
                .sum();
            for &(i, v) in &others {
                for state in (start..states).rev() {
                    if !dp[state].is_finite() {
                        continue;
                    }
                    for (r, &step) in stride.iter().enumerate() {
                        if state / step % radix < seats {
                            dp[state + step] = dp[state + step].max(dp[state] + gain(r, i, v));
                        }
                    }
                }
            }
            for (state, value) in dp.into_iter().enumerate() {
                if !value.is_finite() {
                    continue;
                }
                let mut count = 0;
                let mut used = 0;
                for &step in &stride {
                    let n = state / step % radix;
                    count += n;
                    used += usize::from(n > 0);
                }
                for (r, row) in best.iter_mut().enumerate().skip(used) {
                    for x in &mut row[count..=r * seats] {
                        *x = x.max(value);
                    }
                }
            }
        }
        if !independent {
            for (n, row) in best.iter_mut().enumerate() {
                row[..n * seats].fill(f64::INFINITY);
            }
        }
        Some(best)
    }

    fn skill_count(&self, term: &str) -> Option<i64> {
        if term_member_names(self.package, term).is_empty() {
            return None;
        }
        skill_count_bound(
            self.package,
            self.workers,
            term,
            self.facilities.members as usize,
        )
    }

    fn class_projection_can_keep_old(&self, term: &str) -> bool {
        !term.starts_with("cc.sk.")
            || term == "cc.sk.manu1"
                && ["cc.sk.manu2", "cc.sk.manu3"].iter().any(|t| term_member_names(self.package, t).is_empty())
                && self.workers.iter().flatten().any(|b| b.buff_id.starts_with("manu_skill_change"))
    }

    fn member(&self, buffs: &[ActiveBuff]) -> Option<(f64, bool)> {
        let mut total = mood_peak(buffs)?;
        let mut retained = false;
        for b in buffs {
            let desc = b.description.as_str();
            let group = buff_group_key(&b.buff_id);
            retained |= mood_capacity_can_keep_old(group, desc);
            if b.buff_id.starts_with("manu_skill_limit") {
                // The live writer discards the entire projection if its
                // capacity side cannot be evaluated, not just the capacity.
                if let Some((term, _)) = manufacture_capacity_term(desc) {
                    self.skill_count(term)?;
                    retained |= self.class_projection_can_keep_old(term);
                } else {
                    retained = true;
                }
            }
            if !ROOM_SPEEDS[0].2.iter().any(|p| group.starts_with(p)) {
                continue;
            }
            let p = parse_percent_values(desc);
            let positive = || p.iter().copied().filter(|v| *v > 0.0).sum::<f64>();
            let bonus = match group {
                "manu_prod_spd_addition&cost" | "manu_prod_spd_reduce" => 0.0,
                "manu_prod_spd&manu" | "manu_prod_spd&power" | "manu_prod_spd&trade" => {
                    facility_count_value(desc, &self.facilities)?
                }
                "manu_prod_spd&bd" if desc.contains("基建内") => {
                    p.first()?.max(0.0) + p.get(1)?.max(0.0) * number_after(desc, "最多")? as f64
                }
                "manu_prod_spd_bd_n1" if p.is_empty() => {
                    // 转换说明命中计数分支，但没有百分比，整站可能保留旧投影。
                    retained = true;
                    0.0
                }
                "manu_prod_spd_bd" | "manu_prod_spd&limit&bd" => {
                    if p.iter().any(|v| *v < 0.0) {
                        return None;
                    }
                    resource_scaled_bonus(desc, self.pool, true)?
                }
                "manu_token_prod_spd" => {
                    let term = description_term_id(desc)?;
                    let step = number_after(desc, "每有")?.max(1);
                    // POWER cannot be reassigned by the planner. Match the
                    // same name-based term and integer step as live rules.
                    let count = term_count(self.power_staff.iter().copied(), self.package, &term);
                    p.first()?.max(0.0) * (count / step) as f64
                }
                "manu_prod_spd_addition" => ramp_speed_value(desc, i64::MAX)?,
                "manu_skill_spd1" => {
                    let (term, unit) = class_speed(desc)?;
                    retained |= self.class_projection_can_keep_old(term);
                    unit * self.skill_count(term)? as f64
                }
                "manu_prod_cost_min" => ramp_speed_value(desc, self.max_duration)?,
                "manu_formula_spd&bd" if desc.contains("同一个制造站") => positive(),
                "manu_formula_spd&bd"
                    if desc.starts_with("进驻制造站时，<@cc.kw>")
                        && desc.contains("类配方的生产力")
                        && !desc.contains(['每', '；', '。'])
                        && p.len() == 1 =>
                {
                    // The single unconditional formula percentage is capped
                    // exactly here, rather than treating its family as unknown.
                    p[0].max(0.0)
                }
                "manu_prod_spd"
                | "manu_prod_spd&limit"
                | "manu_prod_spd&limit&cost"
                | "manu_formula_spd"
                | "manu_formula_spd&cost"
                | "manu_formula_spd&limit&cost"
                    if !count_based(desc) =>
                {
                    positive()
                }
                _ => return None,
            };
            // 同组重复、归零、配方和暖机限制在这里只能降低已放宽的正向贡献。
            if (!group.starts_with("manu_formula_spd") && group != "manu_token_prod_spd")
                || self
                    .formulas
                    .iter()
                    .any(|kind| buff_targets_match(&b.targets, Some(kind)))
            {
                total += bonus.max(0.0);
            }
        }
        // Keep successful fresh effects even if another branch can fail;
        // a stale projection and positive fresh effects are separate cases.
        Some((total, retained))
    }
}

fn class_speed(desc: &str) -> Option<(&str, f64)> {
    let (term, effect) = manufacture_term_effect(desc)?;
    let effect = effect.strip_prefix("技能").unwrap_or(effect);
    let (value, "的生产力") = vup_value(effect.strip_prefix("为自身")?)? else {
        return None;
    };
    Some((term, positive_percent(value)?))
}

fn prefix(workers: &mut [(i64, f64)], seats: usize) -> Vec<f64> {
    workers.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut sums = vec![0.0];
    for i in 0..seats {
        sums.push(sums[i] + workers.get(i).map_or(0.0, |w| w.1));
    }
    sums
}

/// Opening-wide fresh manufacturing base when one complete, same-time
/// control assignment is fixed. Other assignments can only remove people
/// from its old or new roster; any stored historical projection is separate.
pub fn conditioned_manufacture_opening_base(
    package: &Package, state: &mut PlayerState, slot: &str, chosen: &[i64], factory_seats: usize, frozen: &[(String, Vec<i64>)],
) -> Option<i64> {
    if !(1..=3).contains(&factory_seats) || !manufacture_formula_speed_scope_enabled(state)
        || !multi_resource_speed_enabled(state) || !crate::trading::PRODUCTION_IDLE.enabled(state)
    { return None; }
    let rooms = RoomSlot::registered(state);
    let before = previous_control_team(package, &rooms, slot, chosen)?;
    let production = crate::resource_points::production_ceiling(package, state, &rooms, frozen)?;
    let all = state.object_keys(&["troop", "chars"])?.iter().map(|id| id.parse::<i64>())
        .collect::<Result<HashSet<_>, _>>().ok()?;
    let ceiling = |state: &mut PlayerState, allowed: &[i64]| -> Option<f64> {
        if allowed.iter().any(|id| *id > 0 && !all.contains(id)) { return None; }
        let excluded: HashSet<_> = all.iter().copied().filter(|id| !allowed.contains(id)).collect();
        let control = crate::mood::manufacture_control_ceiling(package, state, &production, &excluded)?;
        Some(control.hunt.as_ref().map_or(control.speed, |h| control.speed.max(h.control_speed + h.cap)))
    };
    let team = ceiling(state, before)?.max(ceiling(state, chosen)?);
    let extra = basic_speed_buff(package, "MANUFACTURE")?.max(0.0);
    Some(((1.0 + extra * factory_seats as f64 + team) * 10_000.0 + 0.5).ceil() as i64)
}

mod opening;
mod profile;

fn formula_types(package: &Package, recipes: &BTreeSet<String>) -> Result<Vec<String>, String> {
    recipes
        .iter()
        .map(|id| formula_buff_type(package, id))
        .collect::<Option<BTreeSet<_>>>()
        .map(|types| types.into_iter().collect::<Vec<_>>())
        .ok_or_else(|| "缺少配方关联的技能类型".to_owned())
}

fn max_recipe_duration(package: &Package, recipes: &BTreeSet<String>) -> Result<i64, String> {
    recipes
        .iter()
        .map(|id| {
            package
                .record(BUILDING_TABLE, "ManufactFormulas", id)?
                .i64("CostPoint")
        })
        .collect::<Option<Vec<_>>>()
        .ok_or("缺少配方生产点")?
        .into_iter()
        .max()
        .ok_or_else(|| "没有可用配方".to_owned())
}

struct ProductRates {
    rates: Vec<i64>,
    caps: BTreeMap<i64, i64>,
    base: i64,
}

fn mixed_supports(
    gold: &ProductRates,
    experience: &ProductRates,
    full: &profile::Profile,
    rooms: usize,
    seats: usize,
) -> Vec<super::MixedManufactureRate> {
    let timed_profiles = super::mixed_manufacture::timed_profiles(
        &gold.caps,
        &experience.caps,
        &full.fresh_caps,
        [gold.base, experience.base, full.team_base],
    );
    [[1, 1], [1, 2], [2, 1], [1, 3], [3, 1]]
        .into_iter()
        .filter_map(|weights| {
            let mut support = super::mixed_manufacture::build(
                &gold.caps,
                &experience.caps,
                [gold.base, experience.base],
                rooms,
                seats,
                weights,
            )?;
            support.set_timed_profiles(timed_profiles.clone());
            Some(support)
        })
        .collect()
}

/// 固定发电站驻扎、其余房间允许任意换班。各站座位数相同。
pub fn manufacture_speed_ceiling(
    package: &Package,
    state: &mut PlayerState,
    rooms: usize,
    seats: usize,
    recipes: &BTreeSet<String>,
    gold_recipes: &BTreeSet<String>,
    experience_recipes: &BTreeSet<String>,
) -> Result<ManufactureSpeedCeiling, String> {
    if !(1..=9).contains(&rooms)
        || !(1..=3).contains(&seats)
        || !multi_resource_speed_enabled(state)
        || !manufacture_formula_speed_scope_enabled(state)
        || !crate::trading::PRODUCTION_IDLE.enabled(state)
    {
        return Err("需要当前生产时钟、1–9 间制造站和每站 1–3 座".into());
    }
    let slots = RoomSlot::registered(state);
    let production = crate::resource_points::production_ceiling(package, state, &slots, &[])
        .ok_or("资源点公式或设施数据不满足已核对的范围")?;
    let opening = opening::Opening::read(package, state, &slots, rooms, seats)?;
    let control =
        crate::mood::manufacture_control_ceiling(package, state, &production, &opening.locked)
            .ok_or("当前中枢联动尚无已核对的工时上界")?;
    let roster = opening::Roster::read(package, state, &opening)?;
    let links = power_links(&slots, &roster.fixed, &roster.chars, package);
    let power_staff: Vec<_> = slots
        .iter()
        .filter(|slot| slot.room_type == "POWER")
        .flat_map(|slot| &slot.members)
        .filter_map(|id| roster.chars.get(id))
        .collect();
    let facilities = FacilityCounts {
        power: slots
            .iter()
            .filter(|slot| slot.room_type == "POWER")
            .count() as i64
            + control.power
            + links.extra_facilities,
        trading: slots
            .iter()
            .filter(|slot| slot.room_type == "TRADING")
            .count() as i64,
        members: seats as i64,
    };
    let saved = opening.rates();
    let profile = |formulas: Vec<String>| -> Result<_, String> {
        let ctx = Context {
            package,
            workers: &roster.workers,
            pool: &production.pool,
            facilities: FacilityCounts { ..facilities },
            power_staff: &power_staff,
            formulas,
            max_duration: max_recipe_duration(package, recipes)?,
        };
        ctx.profile(rooms, &roster, &links, &control)
    };
    let all_types = formula_types(package, recipes)?;
    let full = profile(all_types.clone())?;
    let single_rate = full.rates[1].max(saved[0]);
    let joint = |rates: &[i64], n: usize| {
        mixed_opening_rate(rates, &saved, full.retained_rooms, single_rate, n)
    };
    let total_rate = joint(&full.rates, rooms);
    // 保留的投影可能来自其他配方。刷新后的工时只取该产品实际认可的技能。
    let product_rates = |recipes: &BTreeSet<String>| -> Result<ProductRates, String> {
        if recipes.is_empty() {
            return Ok(ProductRates {
                rates: vec![0; rooms + 1],
                caps: BTreeMap::new(),
                base: 0,
            });
        }
        let product_types = formula_types(package, recipes)?;
        let combined = |rates: &[i64]| (0..=rooms).map(|n| joint(rates, n)).collect();
        if product_types == all_types {
            return Ok(ProductRates {
                rates: combined(&full.rates),
                caps: full.fresh_caps.clone(),
                base: full.team_base,
            });
        }
        let product = profile(product_types)?;
        Ok(ProductRates {
            rates: combined(&product.rates),
            caps: product.fresh_caps,
            base: product.team_base,
        })
    };
    let gold = product_rates(gold_recipes)?;
    let experience = product_rates(experience_recipes)?;
    let mixed_supports = mixed_supports(&gold, &experience, &full, rooms, seats);
    let opening_gold_crews = opening.gold_crews(
        package,
        &control,
        &roster.chars,
        &full.fresh_caps,
        gold.caps,
    );
    Ok(ManufactureSpeedCeiling {
        total_rate,
        single_rate,
        gold_rates: gold.rates,
        experience_rates: experience.rates,
        mixed_supports,
        retained_rooms: full.retained_rooms,
        occupancy_bound_sources: control.occupancy_bound_sources,
        opening_team_base: full.team_base,
        opening_member_rates: full.team_caps,
        opening_gold_crews,
        control: control.team,
        control_gold: control.gold_team,
        automation: full.automation.into_iter().map(|p| p.0).collect(),
        production: full
            .normal
            .into_iter()
            .filter(|p| p.1 > 0.0)
            .map(|p| p.0)
            .collect(),
    })
}
