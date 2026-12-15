//! 固定设施和养成的瞬时生产上界。资源池限定已核对的内容包，遇到未覆盖的技能退回仓容界。
use super::*;
use std::collections::BTreeSet;

pub struct ManufactureSpeedCeiling {
    /// 包含基础工时，按万分之一生产点/秒向上取整。
    pub total_rate: i64,
    pub single_rate: i64,
    /// 下标为同时生产赤金的站数。允许保留站沿用其他配方的历史峰值。
    pub gold_rates: Vec<i64>,
    pub retained_rooms: usize,
    pub control: Vec<i64>,
    pub production: Vec<i64>,
    pub automation: Vec<i64>,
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

    fn member(&self, buffs: &[ActiveBuff]) -> Option<(f64, bool)> {
        let mut total = mood_peak(buffs)?;
        let mut retained = false;
        for b in buffs {
            let desc = b.description.as_str();
            let group = buff_group_key(&b.buff_id);
            if group == "manu_skill_limit" {
                let (term, _) = manufacture_capacity_term(desc)?;
                self.skill_count(term)?;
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
                    resource_scaled_bonus_all(desc, self.pool)?
                }
                "manu_prod_spd_addition" => ramp_speed_value(desc, i64::MAX)?,
                "manu_skill_spd1" => {
                    let (term, unit) = class_speed(desc)?;
                    unit * self.skill_count(term)? as f64
                }
                "manu_prod_cost_min" => ramp_speed_value(desc, self.max_duration)?,
                "manu_formula_spd&bd" if desc.contains("同一个制造站") => positive(),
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
            if !group.starts_with("manu_formula_spd")
                || self
                    .formulas
                    .iter()
                    .any(|kind| buff_targets_match(&b.targets, Some(kind)))
            {
                total += bonus.max(0.0);
            }
        }
        // 此技能在岗时整个房间走旧速度分支，涣散时则没有任何在岗技能。
        Some((if retained { 0.0 } else { total }, retained))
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

/// 固定发电站驻扎、其余房间允许任意换班。各站座位数相同。
pub fn manufacture_speed_ceiling(
    package: &Package,
    state: &mut PlayerState,
    rooms: usize,
    seats: usize,
    recipes: &BTreeSet<String>,
) -> Option<ManufactureSpeedCeiling> {
    if !(1..=9).contains(&rooms)
        || !(1..=3).contains(&seats)
        || !multi_resource_speed_enabled(state)
        || !manufacture_formula_speed_scope_enabled(state)
        || !crate::trading::production_idle_enabled(state)
    {
        return None;
    }
    let (pool, suppliers) = crate::resource_points::production_pool_with_control(package, state)?;
    let slots = room_slots_of(state);
    let mut old = Vec::new();
    let mut locked = HashSet::new();
    for (slot, room, level, members) in &slots {
        if room == "MANUFACTURE" {
            if crate::room_capacity(package, room, *level)? != seats as i64 || members.len() > seats
            {
                return None;
            }
            let speed = state
                .get_f64(&["building", "rooms", "MANUFACTURE", slot, "buff", "speed"])
                .unwrap_or_default();
            if speed <= -1.0 {
                return None;
            }
            old.push(speed.max(0.0));
        } else if !matches!(room.as_str(), "DORMITORY" | "TRADING" | "CONTROL") {
            locked.extend(members.iter().copied());
        }
    }
    if old.len() != rooms {
        return None;
    }
    let control =
        crate::mood::manufacture_control_ceiling(package, state, &pool, &locked, &suppliers)?;
    let mut chars = HashMap::new();
    let mut fixed = HashMap::new();
    let mut workers = Vec::new();
    let mut ids = Vec::new();
    for key in state.object_keys(&["troop", "chars"])? {
        let inst = key.parse::<i64>().ok()?;
        let id = state.get_str(&["troop", "chars", &key, "charId"])?;
        let level = state
            .get_i64(&["troop", "chars", &key, "level"])
            .unwrap_or(1);
        let phase = state
            .get_i64(&["troop", "chars", &key, "evolvePhase"])
            .unwrap_or(0);
        let skills =
            |room| active_buffs_with_slot_selection(package, &id, level, phase, room, false, true);
        if locked.contains(&inst) {
            fixed.insert(inst, skills("POWER"));
        } else {
            workers.push(skills("MANUFACTURE"));
            ids.push(inst);
        }
        chars.insert(inst, id);
    }
    if slots
        .iter()
        .flat_map(|s| &s.3)
        .any(|id| !chars.contains_key(id))
    {
        return None;
    }
    let links = power_links(&slots, &fixed, &chars, package);
    let facilities = FacilityCounts {
        power: slots.iter().filter(|s| s.1 == "POWER").count() as i64
            + control.power
            + links.extra_facilities,
        trading: slots.iter().filter(|s| s.1 == "TRADING").count() as i64,
        members: seats as i64,
    };
    let mut opening = old
        .into_iter()
        .map(|s| ((1.0 + s) * 10000.0).ceil() as i64)
        .collect::<Vec<_>>();
    opening.sort_unstable_by(|a, b| b.cmp(a));
    let profile = |formulas: Vec<String>| {
        let ctx = Context {
            package,
            workers: &workers,
            pool: &pool,
            facilities: FacilityCounts { ..facilities },
            formulas,
            max_duration: recipes
                .iter()
                .map(|id| {
                    package
                        .record("building_data", "ManufactFormulas", id)?
                        .i64("CostPoint")
                })
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .max()?,
        };
        let names = term_member_names(package, "cc.g.abyssal");
        let mut normal = Vec::new();
        let mut abyss = Vec::new();
        let mut automation = Vec::new();
        let mut retained = 0;
        for (&inst, buffs) in ids.iter().zip(&workers) {
            let (mut value, stale) = ctx.member(buffs)?;
            retained += usize::from(stale);
            // 存档可包含晚于内容包的干员。实际投影只对能解析姓名的成员计算具名联动。
            let name = character_name(package, &chars[&inst]);
            value += name
                .and_then(|name| links.manufacture_speed.get(name))
                .copied()
                .unwrap_or_default()
                .max(0.0);
            let hunter = name.is_some_and(|name| names.iter().any(|n| n == name));
            if links.manufacture_speed.is_empty()
                && buffs.iter().any(|b| facility_family(&b.buff_id))
            {
                if hunter
                    || !buffs
                        .iter()
                        .any(|b| facility_family(&b.buff_id) && zeroes_others(&b.description))
                {
                    return None;
                }
                automation.push((inst, value));
            } else if hunter {
                abyss.push((inst, value));
            } else {
                normal.push((inst, value));
            }
        }
        let places = rooms * seats;
        let frontier = ctx.ordinary_frontier(&ids, &normal, &abyss, rooms);
        let regular = prefix(&mut normal, places);
        let hunters = prefix(&mut abyss, places);
        let facilities = prefix(&mut automation, places);
        let base = 1.0
            + basic_speed_buff(package, "MANUFACTURE")
                .unwrap_or(ROOM_SPEEDS[0].3)
                .max(0.0)
                * seats as f64;
        let hunt = control.hunt.as_ref().map(|h| {
            let available = abyss.iter().filter(|(id, _)| *id != h.holder).count();
            (h, available)
        });
        // 自动化站的普通生产力和集群狩猎归零，仍可提供全局深海人数。
        // 有发电站具名加成时不分离自动化组，允许它和所有普通加成并存。
        let fresh = |n: usize| {
            let mut best = 0.0_f64;
            for z in 0..=automation.len().min(n) {
                let staffed = n - z;
                for k in 0..=abyss.len().min(staffed * seats) {
                    let mut bonus = control.speed * n as f64;
                    if let Some((h, available)) =
                        hunt.filter(|(_, available)| k > 0 && k <= *available)
                    {
                        // 各站按人数线性增加，达到上限后不再增加。固定总人数时均分最优，
                        // 余数必须整人分配。其余站可提供人数，自动化站至少留一座给归零技能。
                        let count = available.min(k + (rooms - staffed) * seats - z);
                        let per = h.per * count as f64;
                        let gain = |members: usize| (per * members as f64).min(h.cap);
                        let q = k / staffed;
                        let r = k % staffed;
                        let local = gain(q) * (staffed - r) as f64 + gain(q + 1) * r as f64;
                        bonus = bonus.max(h.control_speed * n as f64 + local);
                    }
                    let mut ordinary = regular[staffed * seats - k];
                    if let Some(rows) = &frontier {
                        ordinary = ordinary.min(rows[staffed][staffed * seats - k]);
                    }
                    best = best.max(facilities[z * seats] + hunters[k] + ordinary + bonus);
                }
            }
            ((base * n as f64 + best) * 10000.0 + n as f64 * 0.5).ceil() as i64
        };
        let rates = (0..=rooms).map(fresh).collect::<Vec<_>>();
        Some((rates, retained.min(rooms), automation, normal))
    };
    let formulas = recipes
        .iter()
        .map(|id| formula_buff_type(package, id))
        .collect::<Option<Vec<_>>>()?;
    let (fresh, retained_rooms, automation, normal) = profile(formulas)?;
    let single_rate = fresh[1].max(opening[0]);
    let joint = |rates: &[i64], n: usize| {
        (0..=retained_rooms.min(n))
            .map(|k| rates[n - k] + k as i64 * single_rate)
            .max()
            .unwrap_or_default()
            .max(opening[..n].iter().sum::<i64>())
            .min(single_rate * n as i64)
    };
    let total_rate = joint(&fresh, rooms);
    // 保留旧速度的站不必满足新配方的技能条件，其余站必须按贵金属计算。
    let (gold, ..) = profile(vec![String::from("M_GOLD")])?;
    let gold_rates = (0..=rooms).map(|n| joint(&gold, n)).collect();
    Some(ManufactureSpeedCeiling {
        total_rate,
        single_rate,
        gold_rates,
        retained_rooms,
        control: control.team,
        automation: automation.into_iter().map(|p| p.0).collect(),
        production: normal
            .into_iter()
            .filter(|p| p.1 > 0.0)
            .map(|p| p.0)
            .collect(),
    })
}
