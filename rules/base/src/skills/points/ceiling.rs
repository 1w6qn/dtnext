use super::conversion::{apply_rules, transformation_rules};
use super::supply::produce_for_room;
use super::*;

pub(crate) struct ProductionCeiling<'a> {
    pub slots: &'a [RoomSlot],
    pub pool: HashMap<String, i64>,
    /// 按实际可用中枢席位扣除互斥的热情值产出。
    pub suppliers: BTreeMap<i64, i64>,
}

/// 固定布局和养成下放宽派驻冲突。锁定干员可在换班前的原房间或换班后的新房间产出。
/// 该包资源产出随人数、等级单调不减，心情条件只有大于 12 和不超过 12 两档，转化不消耗源点数。
pub(crate) fn production_ceiling<'a>(
    package: &Package,
    state: &mut PlayerState,
    slots: &'a [RoomSlot],
    frozen: &[(String, Vec<i64>)],
) -> Option<ProductionCeiling<'a>> {
    if package.content_hash != "690cf02040c4e55c69f8e2d685cd838704074584d1dc94b48aa7594b85575ea3"
        || !LOCAL_DORM_POINTS.enabled(state)
        || !facility_level_scope_enabled(state)
    {
        return None;
    }
    crate::accrue::building_clock(state)?;
    // 心情投影还会保留缺失 roomId 的已建成槽位。
    let completed = state.object_rows(&["building", "roomSlots"])?
        .filter(|(_, row)| crate::construction::completed_level(*row).is_some_and(|level| level > 0))
        .count();
    if slots.len() != completed {
        return None;
    }
    let mut original_home = BTreeMap::new();
    let mut assigned_home = BTreeMap::new();
    let mut fixed_slots = BTreeSet::new();
    for (id, final_team) in frozen {
        let RoomSlot { room_type: kind, level, .. } = slots.iter().find(|slot| &slot.slot_id == id)?;
        if !matches!(kind.as_str(), "MANUFACTURE" | "TRADING" | "CONTROL") || !fixed_slots.insert(id.as_str()) {
            return None;
        }
        if i64::try_from(final_team.len()).ok()? > crate::room::room_capacity(package, kind, *level)? { return None; }
        for &inst in final_team.iter().filter(|&&id| id > 0) {
            if assigned_home.insert(inst, kind.as_str()).is_some() { return None; }
        }
    }
    let room_fully_fixed = |kind: &str| slots.iter().filter(|slot| slot.room_type == kind)
        .all(|slot| fixed_slots.contains(slot.slot_id.as_str()));
    let mut occupied = BTreeSet::new();
    let mut rooms = BTreeSet::new();
    let mut dorm = DormRoom {
        level: 0,
        occupants: 0,
    };
    let mut dorm_seats = 0_i64;
    let mut room_seats = BTreeMap::<&str, Option<usize>>::new();
    let can_change = |room: &str| matches!(room, "MANUFACTURE" | "TRADING" | "CONTROL" | "DORMITORY");
    let mut fixed = BTreeMap::<i64, &str>::new();
    for RoomSlot { room_type: room, level, members, .. } in slots {
        if *level < 0 || members.iter().any(|inst| !occupied.insert(*inst)) {
            return None;
        }
        for &id in members { original_home.insert(id, room.as_str()); }
        rooms.insert(room.as_str());
        if !can_change(room) {
            fixed.extend(members.iter().map(|&id| (id, room.as_str())));
        }
        // An unrecognized capacity stays unbounded. A populated over-capacity
        // room is never treated as having fewer seats than it started with.
        let capacity = crate::room::room_capacity(package, room, *level)
            .and_then(|n| usize::try_from(n).ok())
            .map(|n| n.max(members.len()));
        let total = room_seats.entry(room.as_str()).or_insert(Some(0));
        *total = total.zip(capacity).and_then(|(a, b)| a.checked_add(b));
        if room == "DORMITORY" {
            let capacity = if *level > 0 {
                crate::room::room_capacity(package, room, *level)?
            } else {
                0
            };
            let seats = capacity.max(i64::try_from(members.len()).ok()?);
            dorm_seats = dorm_seats.checked_add(seats)?;
            dorm.level = dorm.level.max(*level);
            dorm.occupants = dorm.occupants.max(seats);
        }
    }
    let mut ctx = ctx_from_slots(state, slots, true);
    ctx.dorm_occupants = dorm_seats;

    let mut roster = Vec::new();
    let mut sources = Vec::new();
    for key in state.object_keys(&["troop", "chars"])? {
        let operator = Operator::read(state, &key)?;
        let inst = key.parse::<i64>().ok()?;
        roster.push(inst);
        for &room in &rooms {
            // The finite planning model cannot move occupants in or out of
            // power, reception, office, training and the other fixed rooms.
            if match fixed.get(&inst) {
                Some(&home) => home != room,
                None => !can_change(room),
            } {
                continue;
            }
            let buffs = operator.buffs(package, room, false);
            if !buffs.is_empty() {
                let old = original_home.get(&inst).copied();
                let final_home = assigned_home.get(&inst).copied();
                let can_supply = frozen.is_empty() || !can_change(room) || old == Some(room)
                    || final_home == Some(room) || (final_home.is_none() && !room_fully_fixed(room));
                sources.push((inst, room, buffs, can_supply));
            }
        }
    }
    let mut counts = |term: fn(&str) -> Option<&str>| {
        let terms = sources
            .iter()
            .flat_map(|(_, _, buffs, _)| buffs)
            .filter_map(|buff| term(&buff.description));
        term_counts(state, package, &roster, terms)
    };
    ctx.control_factions = counts(control_faction_term);
    // These terms are counted only among occupants of the control center.
    if let Some(Some(seats)) = room_seats.get("CONTROL") {
        let seats = i64::try_from(*seats).ok()?;
        for count in ctx.control_factions.values_mut() {
            *count = (*count).min(seats);
        }
    }
    ctx.external_factions = counts(external_faction_term);
    ctx.work_tag_counts = counts(work_facility_term);

    let mut pool = HashMap::new();
    let mut rules = Vec::new();
    let mut suppliers = BTreeMap::new();
    let mut by_room = BTreeMap::<(String, &str), Vec<i64>>::new();
    for (inst, room, buffs, can_supply) in sources {
        rules.extend(transformation_rules(&buffs));
        if !can_supply { continue; }
        let local = (room == "DORMITORY").then_some(dorm);
        let mut best = HashMap::new();
        for ap in [0.0, MAX_AP as f64] {
            for (tag, points) in produce_for_room(&buffs, &ctx, Some(ap), local) {
                let value = best.entry(tag).or_insert(0_i64);
                *value = (*value).max(points);
            }
        }
        for (tag, points) in best {
            if room == "CONTROL" && tag == "bd_mujica" && points > 0 {
                suppliers.insert(inst, points);
            }
            by_room.entry((tag, room)).or_default().push(points);
        }

    }
    for ((tag, room), mut points) in by_room {
        // Still relax different resources independently and allow the same
        // worker to supply different room types. Within one resource and room
        // type, however, each source needs a distinct seat. The control-room
        // Passion bound already uses named suppliers and charges the seats
        // itself, so preserve all its candidates for that second relaxation.
        if !(room == "CONTROL" && tag == "bd_mujica") {
            if let Some(Some(seats)) = room_seats.get(room) {
                points.sort_unstable_by(|a, b| b.cmp(a));
                points.truncate(*seats);
            }
        }
        let sum = pool.entry(tag).or_insert(0_i64);
        *sum = points.into_iter().try_fold(*sum, i64::checked_add)?;
    }
    apply_rules(&mut pool, &rules).ok()?;
    pool.retain(|_, value| *value > 0);
    Some(ProductionCeiling { slots, pool, suppliers })
}
