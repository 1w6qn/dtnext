use super::{
    basic_speed_buff, character_name, term_member_names, unique_control, ActiveBuff, BTreeMap,
    GoldCrewBound, HashMap, HashSet, Operator, Package, PlayerState, RoomSlot,
};
use crate::mood::ControlBound;

pub(super) struct Opening<'a> {
    slots: &'a [RoomSlot],
    seats: usize,
    saved: Vec<f64>,
    pub(super) locked: HashSet<i64>,
}

impl<'a> Opening<'a> {
    pub(super) fn read(
        package: &Package,
        state: &mut PlayerState,
        slots: &'a [RoomSlot],
        rooms: usize,
        seats: usize,
    ) -> Result<Self, String> {
        let mut saved = Vec::new();
        let mut locked = HashSet::new();
        for RoomSlot {
            slot_id: slot,
            room_type: room,
            level,
            members,
        } in slots
        {
            if room == "MANUFACTURE" {
                if crate::room_capacity(package, room, *level) != Some(seats as i64)
                    || members.len() > seats
                {
                    return Err("制造站座位数不同或存在超额进驻".into());
                }
                let speed = state
                    .get_f64(&["building", "rooms", "MANUFACTURE", slot, "buff", "speed"])
                    .unwrap_or_default();
                if speed <= -1.0 {
                    return Err("原有速度投影不在范围内".into());
                }
                saved.push(speed.max(0.0));
            } else if !matches!(room.as_str(), "DORMITORY" | "TRADING" | "CONTROL") {
                locked.extend(members.iter().copied());
            }
        }
        if saved.len() != rooms {
            return Err("制造站清单和模型的可用房间数不同".into());
        }
        Ok(Self {
            slots,
            seats,
            saved,
            locked,
        })
    }

    pub(super) fn rates(&self) -> Vec<i64> {
        let mut opening = self
            .saved
            .iter()
            .copied()
            .map(|s| ((1.0 + s) * 10000.0).ceil() as i64)
            .collect::<Vec<_>>();
        opening.sort_unstable_by(|a, b| b.cmp(a));
        opening
    }

    pub(super) fn gold_crews(
        &self,
        package: &Package,
        control: &ControlBound,
        chars: &HashMap<i64, String>,
        fresh_caps: &BTreeMap<i64, i64>,
        gold_caps: BTreeMap<i64, i64>,
    ) -> Option<GoldCrewBound> {
        let slots = self.slots;
        let seats = self.seats;
        let hunt = control.hunt.as_ref()?;
        let group = term_member_names(package, "cc.g.abyssal");
        if group.is_empty() || gold_caps.is_empty() || seats > 3 || self.saved.len() != 3 {
            return None;
        }
        let is_hunter = |id: &i64| {
            chars
                .get(id)
                .and_then(|c| character_name(package, c))
                .is_some_and(|n| group.iter().any(|g| n == g))
        };
        if unique_control(slots)?.members.contains(&hunt.holder)
            || slots
                .iter()
                .filter(|slot| slot.room_type == "MANUFACTURE")
                .flat_map(|slot| &slot.members)
                .any(is_hunter)
        {
            return None;
        }
        let fixed_rooms = slots.iter().filter(|slot| slot.room_type == "MANUFACTURE");
        let ordinary_control = (control.speed * 10000.0).ceil() as i64;
        let hunt_control = (hunt.control_speed * 10000.0).ceil() as i64;
        let base = ((1.0 + basic_speed_buff(package, "MANUFACTURE")?.max(0.0) * seats as f64)
            * 10000.0
            + 0.5)
            .ceil() as i64;
        // 首次换班前只能从原班组减员。原班组没有深海猎人，按全配方的最大加成估计。
        let prior_peak = fixed_rooms.zip(self.saved.iter().copied()).try_fold(
            0_i64,
            |peak, (slot, saved)| {
                let saved = ((1.0 + saved) * 10000.0).ceil() as i64;
                let projected = slot.members.iter().try_fold(
                    base.checked_add(ordinary_control.max(hunt_control))?,
                    |sum, id| sum.checked_add(*fresh_caps.get(id)?),
                )?;
                Some(peak.max(saved).max(projected))
            },
        )?;
        Some(GoldCrewBound {
            prior_peak,
            base,
            ordinary_control,
            hunt_control,
            hunt_per: (hunt.per * 10000.0).ceil() as i64,
            hunt_cap: (hunt.cap * 10000.0).ceil() as i64,
            hunt_holder: hunt.holder,
            workers: gold_caps
                .into_iter()
                .map(|(id, gain)| (id, gain, is_hunter(&id)))
                .collect(),
        })
    }
}

pub(super) struct Roster {
    pub(super) chars: HashMap<i64, String>,
    pub(super) fixed: HashMap<i64, Vec<ActiveBuff>>,
    pub(super) workers: Vec<Vec<ActiveBuff>>,
    pub(super) ids: Vec<i64>,
}

impl Roster {
    pub(super) fn read(
        package: &Package,
        state: &mut PlayerState,
        opening: &Opening<'_>,
    ) -> Result<Self, String> {
        let mut chars = HashMap::new();
        let mut fixed = HashMap::new();
        let mut workers = Vec::new();
        let mut ids = Vec::new();
        for key in state
            .object_keys(&["troop", "chars"])
            .ok_or("缺少干员清单")?
        {
            let inst = key.parse::<i64>().map_err(|_| "干员实例号无效")?;
            let operator = Operator::read(state, &key).ok_or("缺少干员模板")?;
            let skills = |room| operator.buffs(package, room, false, true);
            if opening.locked.contains(&inst) {
                fixed.insert(inst, skills("POWER"));
            } else {
                workers.push(skills("MANUFACTURE"));
                ids.push(inst);
            }
            chars.insert(inst, operator.id);
        }
        if opening
            .slots
            .iter()
            .flat_map(|slot| &slot.members)
            .any(|id| !chars.contains_key(id))
        {
            return Err("存在未登记的驻扎干员".into());
        }
        Ok(Self {
            chars,
            fixed,
            workers,
            ids,
        })
    }
}
