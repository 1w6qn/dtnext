use super::*;

#[derive(Default)]
pub(super) struct PowerLinks<'a> {
    pub(super) extra_facilities: i64,
    pub(super) manufacture_speed: BTreeMap<&'a str, f64>,
}

pub(crate) fn control_power_bonus(
    description: &str, stationed: impl FnOnce(&str) -> bool,
) -> i64 {
    if keyword_after(description, "如果").is_some_and(stationed) {
        number_after(description, "额外").unwrap_or_default()
    } else {
        0
    }
}

pub(crate) fn power_room_count(
    slots: &[RoomSlot],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    char_ids: &HashMap<i64, String>,
    package: &Package,
) -> i64 {
    slots.iter().filter(|slot| slot.room_type == "POWER").count() as i64
        + power_links(slots, active, char_ids, package).extra_facilities
}

pub(super) fn power_links<'a>(
    slots: &[RoomSlot],
    active: &'a HashMap<i64, Vec<ActiveBuff>>,
    char_ids: &HashMap<i64, String>,
    package: &Package,
) -> PowerLinks<'a> {
    let stations: Vec<_> = slots
        .iter()
        .filter(|slot| slot.room_type == "POWER")
        .collect();
    let mut links = PowerLinks::default();
    for station in &stations {
        for buff in station.members.iter().filter_map(|inst| active.get(inst)).flatten() {
            let desc = &buff.description;
            match buff_group_key(&buff.buff_id) {
                "power_count" => {
                    let term = some_or!(description_term_id(desc), continue);
                    let others = stations
                        .iter()
                        .filter(|other| other.slot_id != station.slot_id)
                        .flat_map(|slot| &slot.members)
                        .filter_map(|inst| char_ids.get(inst));
                    if term_count(others, package, term) == 0 {
                        links.extra_facilities = links
                            .extra_facilities
                            .max(number_after(desc, "额外").unwrap_or(0));
                    }
                }
                "power_prod_spd_P" => {
                    if let (Some(name), Some(speed)) = (
                        keyword_after(desc, "进驻发电站时"),
                        parse_percent_values(desc).first().copied(),
                    ) {
                        let bonus = links.manufacture_speed.entry(name).or_default();
                        *bonus = bonus.max(speed);
                    }
                }
                _ => {}
            }
        }
    }
    let control_bonus = slots.iter()
        .filter(|slot| slot.room_type == "CONTROL")
        .flat_map(|slot| &slot.members)
        .filter_map(|inst| active.get(inst))
        .flatten()
        .filter(|buff| buff.family().is("control_pow_bot"))
        .map(|buff| control_power_bonus(&buff.description, |name| {
            stations.iter().flat_map(|slot| &slot.members)
                .filter_map(|inst| char_ids.get(inst))
                .any(|id| character_name(package, id) == Some(name))
        }))
        .max()
        .unwrap_or_default();
    links.extra_facilities += control_bonus;
    links
}
