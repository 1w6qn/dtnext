use super::*;

/// 长单工时界使用的贸易加成。全球技能按族取最高，局部技能按持有者放宽，
/// 允许贸易分支和最大资源池同时生效。仅由已核对内容包的速度界调用。
pub(crate) fn trade_control_ceiling(
    package: &Package,
    state: &mut PlayerState,
    pool: &HashMap<String, i64>,
) -> Option<f64> {
    if !control_trade_threshold_enabled(state) {
        return None;
    }
    let mut groups = BTreeMap::<String, f64>::new();
    let mut local = 0.0;
    for key in state.object_keys(&["troop", "chars"])? {
        let path = |field| ["troop", "chars", key.as_str(), field];
        let id = state.get_str(&path("charId"))?;
        let level = state.get_i64(&path("level")).unwrap_or(1);
        let phase = state.get_i64(&path("evolvePhase")).unwrap_or(0);
        for buff in
            active_buffs_with_slot_selection(package, &id, level, phase, "CONTROL", false, true)
        {
            let family = buff_group_key(&buff.buff_id);
            let desc = &buff.description;
            let speed = match family {
                "control_tra_limit&spd3" => {
                    local += parse_percent_values(desc).first()?.max(0.0);
                    continue;
                }
                "control_tra_limit&spd" | "control_tra_limit&spd2" => {
                    local += 3.0 * parse_percent_values(desc).first()?.max(0.0);
                    continue;
                }
                "control_tra_spd" | "control_prod_tra_spd" => {
                    *parse_percent_values(desc).first()?
                }
                "control_mp_bd&trade" => resource_scaled_control_value(desc, pool)?.1,
                _ if control_target_room(&buff.buff_id) == Some("TRADING") => return None,
                _ => continue,
            };
            let best = groups.entry(family.to_owned()).or_default();
            *best = best.max(speed);
        }
    }
    Some(local + groups.values().sum::<f64>())
}

struct Gain {
    holder: i64,
    partner: Option<i64>,
    speed: f64,
}

#[derive(Default)]
struct Best {
    gold: f64,
    team: Vec<i64>,
}

// 每个全局技能族只取一个来源。不同技能可以共用持有者或搭档，但不能多占中枢席位。
fn best_speed(groups: &[Vec<Gain>], seats: usize, used: &mut HashSet<i64>) -> Best {
    let Some((first, rest)) = groups.split_first() else {
        let mut team: Vec<_> = used.iter().copied().collect();
        team.sort_unstable();
        return Best {
            team,
            ..Best::default()
        };
    };
    let mut best = best_speed(rest, seats, used);
    for gain in first {
        let holder = used.insert(gain.holder);
        let partner = gain.partner.filter(|id| used.insert(*id));
        if used.len() <= seats {
            let next = best_speed(rest, seats, used);
            let gold = next.gold + gain.speed;
            if gold > best.gold || (gold == best.gold && next.team.len() < best.team.len()) {
                best.gold = gold;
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
    pub power: i64,
    pub hunt: Option<Hunt>,
}

pub(crate) struct Hunt {
    pub holder: i64,
    pub per: f64,
    pub cap: f64,
    pub control_speed: f64,
}

/// 赤金可以享受所有普通加成。分别计算是否需要为集群狩猎预留中枢席位的上界。
pub(crate) fn manufacture_control_ceiling(
    package: &Package,
    state: &mut PlayerState,
    pool: &HashMap<String, i64>,
    excluded: &HashSet<i64>,
) -> Option<ControlBound> {
    let mut seats = 0;
    let mut factory_seats = 0;
    let mut power_staff = HashSet::new();
    let mut occupancy = RoomOccupancy {
        faction_roster: control_faction_roster_enabled(state),
        ..RoomOccupancy::default()
    };
    for (_, room, level, members) in crate::room_speed::room_slots_of(state) {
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
                let (_, value) = control_coefficient_value(
                    buff, *holder, &members, &occupancy, package, pool, true, true, true, true,
                )?;
                value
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
            };
            if desc.contains("当与") && desc.contains("一起工作") {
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
    let best = best_speed(&groups, seats, &mut HashSet::new());
    let hunt = if let Some((per, cap)) = projection.abyssal_manufacture {
        let holder = leader?;
        let control_speed = best_speed(&groups, seats, &mut HashSet::from([holder])).gold;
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
        power: projection.extra_power_facilities,
        hunt,
    })
}
