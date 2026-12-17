use super::*;

/// 长单工时界使用的贸易加成。全球技能按族取最高，局部技能按持有者放宽，
/// 允许贸易分支和最大资源池同时生效。仅由已核对内容包的速度界调用。
pub(crate) fn trade_control_ceiling(
    package: &Package, state: &mut PlayerState, pool: &HashMap<String, i64>, allowed: Option<&[i64]>,
) -> Option<f64> {
    trade_control_ceiling_with_mandatory(package, state, pool, allowed, None)
}

pub(crate) fn trade_control_ceiling_with_mandatory(
    package: &Package,
    state: &mut PlayerState,
    pool: &HashMap<String, i64>,
    allowed: Option<&[i64]>,
    mandatory: Option<i64>,
) -> Option<f64> {
    if !control_trade_threshold_enabled(state) {
        return None;
    }
    let slots = crate::room_speed::room_slots_of(state);
    let mut seats = 0;
    let mut fixed = HashSet::new();
    for (_, room, level, members) in &slots {
        if room == "CONTROL" {
            let cap = usize::try_from(crate::room_capacity(package, room, *level)?).ok()?;
            seats += cap.max(members.len());
        } else if !matches!(room.as_str(), "MANUFACTURE" | "TRADING" | "DORMITORY") {
            fixed.extend(members.iter().copied());
        }
    }
    let mut roster = Vec::new();
    let mut required = None;
    for key in state.object_keys(&["troop", "chars"])? {
        let inst = key.parse::<i64>().ok()?;
        if fixed.contains(&inst) || allowed.is_some_and(|current| !current.contains(&inst)) {
            continue;
        }
        let path = |field| ["troop", "chars", key.as_str(), field];
        let id = state.get_str(&path("charId"))?;
        let level = state.get_i64(&path("level")).unwrap_or(1);
        let phase = state.get_i64(&path("evolvePhase")).unwrap_or(0);
        let mut local = 0.0;
        let mut gain = [0.0_f64; 3];
        for buff in
            active_buffs_with_slot_selection(package, &id, level, phase, "CONTROL", false, true)
        {
            let family = buff_group_key(&buff.buff_id);
            let desc = &buff.description;
            let (index, speed) = match family {
                "control_tra_limit&spd3" => {
                    local += parse_percent_values(desc).first()?.max(0.0);
                    continue;
                }
                "control_tra_limit&spd" | "control_tra_limit&spd2" => {
                    local += 3.0 * parse_percent_values(desc).first()?.max(0.0);
                    continue;
                }
                "control_tra_spd" => (0, *parse_percent_values(desc).first()?),
                "control_prod_tra_spd" => (1, *parse_percent_values(desc).first()?),
                "control_mp_bd&trade" => (2, resource_scaled_control_value(desc, pool)?.1),
                _ if control_target_room(&buff.buff_id) == Some("TRADING") => return None,
                _ => continue,
            };
            gain[index] = gain[index].max(speed);
        }
        if mandatory == Some(inst) {
            required = Some((local, gain));
            continue;
        }
        if local > 0.0 || gain.iter().any(|&x| x > 0.0) {
            roster.push((local, gain));
        }
    }
    if mandatory.is_some() && required.is_none() { return None; }
    trade_control_seat_bound(seats, roster, required)
}

fn trade_control_seat_bound(
    seats: usize, roster: Vec<(f64, [f64; 3])>, required: Option<(f64, [f64; 3])>,
) -> Option<f64> {
    // Each occupant consumes one seat. Charge a global family to at most one
    // occupant, while allowing all positive local effects from those selected.
    let seats = seats.min(roster.len() + usize::from(required.is_some()));
    let mut best = vec![[f64::NEG_INFINITY; 8]; seats + 1];
    if let Some((local, gain)) = required {
        for (mask, amount) in best.get_mut(1)?.iter_mut().enumerate() {
            *amount = local + gain.iter().enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0).map(|(_, v)| v).sum::<f64>();
        }
    } else { best[0][0] = 0.0; }
    for (local, gain) in roster {
        for count in (0..seats).rev() {
            for used in 0..8 {
                let free = 7 ^ used;
                let mut take = free;
                loop {
                    let extra = gain.iter().enumerate().filter(|(i, _)| take & (1 << i) != 0)
                        .map(|(_, value)| value).sum::<f64>();
                    best[count + 1][used | take] =
                        best[count + 1][used | take].max(best[count][used] + local + extra);
                    if take == 0 {
                        break;
                    }
                    take = (take - 1) & free;
                }
            }
        }
    }
    Some(best.into_iter().flatten().fold(0.0, f64::max))
}

struct Gain {
    holder: i64,
    partner: Option<i64>,
    speed: f64,
    passion: Option<Passion>,
}

struct Passion {
    outside: i64,
    suppliers: Vec<(i64, i64)>,
    base: f64,
    step: f64,
    per: f64,
}

impl Passion {
    fn speed_and_suppliers(&self, seats: usize, used: &HashSet<i64>) -> (f64, Vec<i64>) {
        // 已在队内的供给者不再占位，其余按产出降序填满空位。
        let mut free = seats - used.len();
        let mut points = self.outside;
        let mut added = Vec::new();
        for &(id, value) in &self.suppliers {
            if !used.contains(&id) {
                if free == 0 {
                    continue;
                }
                free -= 1;
                added.push(id);
            }
            points += value;
        }
        (self.base + (points as f64 / self.step).floor() * self.per, added)
    }
}

#[derive(Default)]
struct Best {
    gold: f64,
    gold_team: Vec<i64>,
    // 推荐队伍仍按放宽资源池后的分数排序，避免改变启发式选人。
    relaxed: f64,
    team: Vec<i64>,
}

// 每个全局技能族只取一个来源。不同技能可以共用持有者或搭档，但不能多占中枢席位。
fn best_speed(
    groups: &[Vec<Gain>],
    seats: usize,
    used: &mut HashSet<i64>,
    passion: Option<&Passion>,
) -> Best {
    let Some((first, rest)) = groups.split_first() else {
        let mut team: Vec<_> = used.iter().copied().collect();
        team.sort_unstable();
        let (gold, added) = passion.map_or_else(|| (0.0, Vec::new()), |skill| skill.speed_and_suppliers(seats, used));
        let mut gold_team = team.clone();
        gold_team.extend(added);
        gold_team.sort_unstable();
        return Best {
            gold,
            gold_team,
            team,
            ..Best::default()
        };
    };
    let mut best = best_speed(rest, seats, used, passion);
    for gain in first {
        let holder = used.insert(gain.holder);
        let partner = gain.partner.filter(|id| used.insert(*id));
        if used.len() <= seats {
            let next = best_speed(rest, seats, used, gain.passion.as_ref().or(passion));
            let fixed = if gain.passion.is_some() {
                0.0
            } else {
                gain.speed
            };
            let actual = next.gold + fixed;
            if actual > best.gold || (actual == best.gold && next.gold_team.len() < best.gold_team.len()) {
                best.gold = actual;
                best.gold_team = next.gold_team;
            }
            let relaxed = next.relaxed + gain.speed;
            if relaxed > best.relaxed
                || (relaxed == best.relaxed && next.team.len() < best.team.len())
            {
                best.relaxed = relaxed;
                best.team = next.team;
            }
        }
        if let Some(id) = partner {
            used.remove(&id);
        }
        if holder {
            used.remove(&gain.holder);
        }
    }
    best
}

#[derive(Default)]
pub(crate) struct ControlBound {
    pub speed: f64,
    pub team: Vec<i64>,
    pub gold_team: Vec<i64>,
    pub power: i64,
    pub occupancy_bound_sources: usize,
    pub hunt: Option<Hunt>,
}

pub(crate) struct Hunt {
    pub holder: i64,
    pub per: f64,
    pub cap: f64,
    pub control_speed: f64,
}

fn broad_manufacture_occupancy_gain(desc: &str, rooms: usize, roster: usize) -> Option<Option<f64>> {
    // Earlier native branches are priced against the actual (fixed) power
    // room or separately via same-center partner masks and resource bounds.
    if (desc.contains("当与") && desc.contains("一起工作")) || desc.contains("台以上") {
        return Some(None);
    }
    let rooms_rule = desc.contains("每个存在");
    let room_members = desc.contains("每个进驻在");
    let all_members = desc.contains("每有") && desc.contains("干员") && !desc.contains("热情值");
    if !rooms_rule && !room_members && !all_members { return Some(None); }
    let gains = parse_percent_values(desc);
    let base = gains.first()?.max(0.0);
    if rooms_rule { return Some(Some(base * rooms as f64)); }
    let amount = base * roster as f64;
    Some(Some(if room_members { amount }
        else { amount.min(gains.get(1).copied().unwrap_or(f64::INFINITY).max(0.0)) }))
}

#[cfg(test)]
mod tests {
    use super::{broad_manufacture_occupancy_gain as gain, trade_control_seat_bound};

    #[test]
    fn mandatory_empty_control_effect_still_uses_the_exact_seat() {
        let available = vec![(0.0, [0.5, 0.0, 0.0]), (0.0, [0.0, 0.25, 0.0])];
        assert_eq!(trade_control_seat_bound(2, available.clone(), None), Some(0.75));
        assert_eq!(trade_control_seat_bound(2, available.clone(), Some((0.0, [0.0; 3]))), Some(0.5));
        // The mandatory controller must yield its first family to the
        // stronger optional controller, without losing its second family.
        assert_eq!(trade_control_seat_bound(2, available, Some((0.0, [0.125, 0.25, 0.0]))), Some(0.75));
        assert_eq!(trade_control_seat_bound(0, vec![], Some((0.0, [0.0; 3]))), None);
    }

    #[test]
    fn non_power_occupancy_cannot_be_priced_as_absent() {
        assert_eq!(gain("每个存在对应干员的制造站，生产力<@cc.vup>+25%</>", 4, 9), Some(Some(1.0)));
        assert_eq!(gain("每个进驻在制造站的干员，生产力<@cc.vup>+25%</>", 4, 9), Some(Some(2.25)));
        assert_eq!(gain("每有1名干员<@cc.vup>+25%</>，至多<@cc.vup>+100%</>", 4, 9), Some(Some(1.0)));
        assert_eq!(gain("2台以上进驻在发电站时，生产力<@cc.vup>+25%</>", 4, 9), Some(None));
        assert_eq!(gain("每个存在特殊人员的制造站", 4, 9), None);
    }
}

/// 赤金可以享受所有普通加成。分别计算是否需要为集群狩猎预留中枢席位的上界。
pub(crate) fn manufacture_control_ceiling(
    package: &Package,
    state: &mut PlayerState,
    pool: &HashMap<String, i64>,
    excluded: &HashSet<i64>,
    suppliers: &BTreeMap<i64, i64>,
) -> Option<ControlBound> {
    let mut seats = 0;
    let mut factory_seats = 0;
    let mut power_staff = HashSet::new();
    let mut occupancy = RoomOccupancy {
        faction_roster: control_faction_roster_enabled(state),
        ..RoomOccupancy::default()
    };
    let layout = crate::room_speed::room_slots_of(state);
    let room_count = layout.len();
    let troop_size = state.object_len(&["troop", "chars"])?;
    for (_, room, level, members) in layout {
        if room == "POWER" {
            power_staff.extend(members.iter().copied());
            let ids = members
                .iter()
                .filter_map(|inst| state.get_str(&["troop", "chars", &inst.to_string(), "charId"]))
                .collect();
            occupancy.slots.push((room, ids));
        } else if matches!(room.as_str(), "CONTROL" | "MANUFACTURE") {
            let capacity = usize::try_from(crate::room_capacity(package, &room, level)?).ok()?;
            let capacity = capacity.max(members.len());
            if room == "CONTROL" {
                seats += capacity;
            } else {
                factory_seats = factory_seats.max(capacity);
            }
        }
    }
    if seats == 0 {
        return Some(ControlBound::default());
    }
    let mut members = Vec::new();
    let mut active = HashMap::new();
    for key in state.object_keys(&["troop", "chars"])? {
        let inst = key.parse::<i64>().ok()?;
        if excluded.contains(&inst) || power_staff.contains(&inst) {
            continue;
        }
        let Some(id) = state.get_str(&["troop", "chars", &key, "charId"]) else {
            continue;
        };
        let level = state
            .get_i64(&["troop", "chars", &key, "level"])
            .unwrap_or(1);
        let phase = state
            .get_i64(&["troop", "chars", &key, "evolvePhase"])
            .unwrap_or(0);
        let buffs =
            active_buffs_with_slot_selection(package, &id, level, phase, "CONTROL", false, true);
        if !buffs.is_empty() {
            active.insert(inst, buffs);
        }
        members.push((inst, id));
    }
    members.sort_unstable_by_key(|(inst, _)| *inst);
    let projection = control_projection_from_active(
        &members, &active, package, 0.0, &occupancy, true, true, true, pool, true, false, false,
        true,
    );
    let mut leader = None;
    let mut occupancy_bound_sources = 0;
    let mut groups = BTreeMap::<_, Vec<Gain>>::new();
    for (holder, _) in &members {
        for buff in active.get(holder).into_iter().flatten() {
            let family = buff_group_key(&buff.buff_id);
            if family == "control_mp_aegir2" && leader.replace(*holder).is_some() {
                return None;
            }
            let desc = &buff.description;
            let local = room_product_family(buff, true) == Some("MANUFACTURE");
            let speed = if local {
                // 本地派系按持有者叠加，假设最大房间的每个席位都满足条件。
                let per_member = parse_percent_values(desc).into_iter().fold(0.0, f64::max);
                per_member * factory_seats as f64
            } else if family == "control_prod_tra_spd" {
                // 实地与外势的上限不能直接比较，允许选择制造分支。
                *parse_percent_values(desc).get(1)?
            } else if control_target_room(&buff.buff_id) == Some("MANUFACTURE") {
                if let Some(bound) = broad_manufacture_occupancy_gain(desc, room_count, troop_size)? {
                    occupancy_bound_sources += usize::from(bound > 0.0);
                    bound
                } else {
                    let (_, value) = control_coefficient_value(
                        buff, *holder, &members, &occupancy, package, pool, true, true, true, true,
                    )?;
                    value
                }
            } else {
                continue;
            };
            if speed <= 0.0 {
                continue;
            }
            let group = groups
                .entry((family, local.then_some(*holder)))
                .or_default();
            let gain = |partner| Gain {
                holder: *holder,
                partner,
                speed,
                passion: None,
            };
            if family == "control_prod_bd_spd" {
                // 只扣中枢直接产出。转化和其他房间仍按全员同时在岗放宽。
                let (before, after) = desc.split_once("每有")?;
                let (_, scaled) = desc.split_once("<$cc.bd_mujica>")?;
                let step = *parse_vup_values(after).first()?;
                let per = *parse_percent_values(scaled).first()?;
                if step <= 0.0 || per < 0.0 {
                    return None;
                }
                let outside =
                    pool.get("bd_mujica").copied().unwrap_or(0) - suppliers.values().sum::<i64>();
                let mut eligible: Vec<_> = suppliers
                    .iter()
                    .filter(|(id, _)| active.contains_key(*id))
                    .map(|(&id, &value)| (id, value))
                    .collect();
                eligible.sort_unstable_by_key(|&(id, value)| (std::cmp::Reverse(value), id));
                group.push(Gain {
                    passion: Some(Passion {
                        outside,
                        suppliers: eligible,
                        base: parse_percent_values(before).first().copied().unwrap_or(0.0),
                        step,
                        per,
                    }),
                    ..gain(None)
                });
            } else if desc.contains("当与") && desc.contains("一起工作") {
                let (kind, term) = parse_faction_term(desc)?;
                for (inst, id) in &members {
                    if inst != holder && occupancy.matches_faction(package, id, kind, term) {
                        group.push(gain(Some(*inst)));
                    }
                }
            } else {
                group.push(gain(None));
            }
        }
    }
    let groups: Vec<_> = groups.into_values().collect();
    let best = best_speed(&groups, seats, &mut HashSet::new(), None);
    let hunt = if let Some((per, cap)) = projection.abyssal_manufacture {
        let holder = leader?;
        let control_speed = best_speed(&groups, seats, &mut HashSet::from([holder]), None).gold;
        Some(Hunt {
            holder,
            per,
            cap,
            control_speed,
        })
    } else {
        None
    };
    Some(ControlBound {
        speed: best.gold,
        team: best.team,
        gold_team: best.gold_team,
        power: projection.extra_power_facilities,
        occupancy_bound_sources,
        hunt,
    })
}
