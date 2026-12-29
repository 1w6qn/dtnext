use super::conversion::{apply_rules, transformation_rules};
use super::*;

pub(super) fn for_each_producer<'a>(
    state: &mut PlayerState,
    slots: &'a [RoomSlot],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    package: Option<&Package>,
    mut visit: impl FnMut(&'a RoomSlot, &[ActiveBuff], HashMap<String, i64>),
) {
    let ctx = ctx_from_active(state, slots, active, package);
    let local = LOCAL_DORM_POINTS.enabled(state);
    for slot in slots {
        let dorm = (local && slot.room_type == "DORMITORY").then_some(DormRoom {
            level: slot.level,
            occupants: slot.members.len() as i64,
        });
        for inst in &slot.members {
            let buffs = some_or!(active.get(inst), continue);
            let ap = read_building_ap(state, &inst.to_string()).unwrap_or(MAX_AP as f64);
            let mut points = produce_for_room(buffs, &ctx, Some(ap), dorm);
            if let Some(package) = package.filter(|_| {
                buffs.iter().any(|buff| buff.family().is("control_prod_tra_spd"))
            }) {
                let power_staff = slots.iter()
                    .filter(|slot| slot.room_type == "POWER")
                    .flat_map(|slot| &slot.members)
                    .filter_map(|inst| {
                        let id = state.get_str(&["troop", "chars", &inst.to_string(), "charId"])?;
                        Some((*inst, id))
                    })
                    .collect();
                let power = crate::room::speed::power_room_count(slots, active, &power_staff, package);
                let count = |room: &str| slots.iter().filter(|slot| slot.room_type == room).count() as i64;
                // 两个产出公式只写在 cc.bd_wang_1 和 cc.bd_wang_2 的术语说明中。
                points.insert("bd_wang_1".to_owned(), count("TRADING") + power);
                points.insert("bd_wang_2".to_owned(), count("MANUFACTURE"));
            }
            visit(slot, buffs, points);
        }
    }
}

pub fn resource_pool_from_active(
    state: &mut PlayerState,
    slots: &[RoomSlot],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    package: Option<&Package>,
) -> RuleResult<HashMap<String, i64>> {
    let mut pool = HashMap::new();
    let mut rules = Vec::new();
    for_each_producer(state, slots, active, package, |_, buffs, points| {
        for (tag, value) in points {
            *pool.entry(tag).or_insert(0) += value;
        }
        rules.extend(transformation_rules(buffs));
    });
    apply_rules(&mut pool, &rules)?;
    pool.retain(|_, value| *value > 0);
    Ok(pool)
}

pub fn resource_point_produce(
    buffs: &[ActiveBuff],
    ctx: &ResourcePointCtx,
    self_ap: Option<i64>,
) -> HashMap<String, i64> {
    produce_for_room(buffs, ctx, self_ap.map(|ap| ap as f64), None)
}

fn add_scaled_production(
    output: &mut HashMap<String, i64>,
    clause: &str,
    scale: impl Fn(i64) -> i64,
) {
    for tag in resource_tags(clause) {
        if let Some(value) = value_for_tag(clause, tag) {
            let gain = scale(value as i64);
            if gain != 0 {
                *output.entry(tag.to_string()).or_insert(0) += gain;
            }
        }
    }
}

pub(super) fn produce_for_room(
    buffs: &[ActiveBuff],
    ctx: &ResourcePointCtx,
    self_ap: Option<f64>,
    dorm: Option<DormRoom>,
) -> HashMap<String, i64> {
    let mut out: HashMap<String, i64> = HashMap::new();
    for buff in buffs {
        let desc = buff.description.as_str();
        if !desc.contains("<$cc.") && !desc.contains("工程机器人") {
            continue;
        }
        for clause in desc
            .split("；")
            .flat_map(|part| part.split(";"))
            .flat_map(|part| part.split("，同时"))
        {
            if !clause.contains("<$cc.")
                && !(clause.contains("工程机器人") && clause.contains("每级"))
            {
                continue;
            }
            let cleaned = strip_transformation(clause);
            let is_robot = cleaned.contains("工程机器人") && cleaned.contains("每级");
            if !cleaned.contains("<$cc.") && !is_robot {
                continue;
            }
            if is_consumption_clause(cleaned) {
                continue;
            }
            // 阈值子句（`如果…达到 N 瓶，则额外提升 X%`）只描述加成门槛，不产出资源点。
            if cleaned.contains("达到") {
                continue;
            }
            // 中枢专属句式也匹配后面的通用派系条件，必须先处理。
            if cleaned.contains("中枢内每有") {
                let term = some_or!(control_faction_term(cleaned), continue);
                let count = ctx.control_factions.get(term).copied().unwrap_or(0);
                let step = some_or!(step_after_phrase(cleaned, "中枢内每有"), continue);
                if step <= 0 || count <= 0 {
                    continue;
                }
                add_scaled_production(&mut out, cleaned, |value| value * (count / step));
                continue;
            }
            if cleaned.contains("宿舍和活动室以外") {
                let term = some_or!(work_facility_term(cleaned), continue);
                let cap = plain_number_after(cleaned, "最多")
                    .unwrap_or(i64::MAX)
                    .max(0);
                let count = ctx
                    .work_tag_counts
                    .get(term)
                    .copied()
                    .unwrap_or(0)
                    .min(cap);
                if count <= 0 {
                    continue;
                }
                let step = if cleaned.contains("每个") {
                    1
                } else {
                    let from = cleaned.find("每有").unwrap_or(0);
                    match first_number_after(cleaned, from) {
                        Some(number) if number.value as i64 > 0 => number.value as i64,
                        _ => continue,
                    }
                };
                add_scaled_production(&mut out, cleaned, |value| value * count / step);
                continue;
            }
            if cleaned.contains("每个招募位") {
                let slots = ctx.extra_recruit_slots.max(0);
                if slots <= 0 {
                    continue;
                }
                add_scaled_production(&mut out, cleaned, |value| value * slots);
                continue;
            }
            if cleaned.contains("每有") && cleaned.contains("名<$cc.") {
                let term = some_or!(external_faction_term(cleaned), continue);
                let count = ctx.external_factions.get(term).copied().unwrap_or(0);
                let step = some_or!(step_after_phrase(cleaned, "每有").filter(|step| *step > 0), continue);
                let cap = plain_number_after(cleaned, "最多")
                    .unwrap_or(i64::MAX)
                    .max(0);
                let count = count.min(cap);
                if count <= 0 {
                    continue;
                }
                add_scaled_production(&mut out, cleaned, |value| value * (count / step));
                continue;
            }
            if cleaned.contains("名<$cc.") {
                continue;
            }
            if is_robot {
                let cap = cleaned
                    .find("上限")
                    .and_then(|pos| first_number_after(cleaned, pos))
                    .map(|number| number.value as i64)
                    .unwrap_or(i64::MAX);
                let robots = ctx.facility_level_sum.min(cap.max(0));
                if robots > 0 {
                    *out.entry("bd_malist".to_string()).or_insert(0) += robots;
                }
                continue;
            }
            if let Some(pos) = cleaned.find("宿舍内每有") {
                if !cleaned.contains("名干员") {
                    continue;
                }
                let step = some_or!(first_number_in_any_tag_after(cleaned, pos), continue);
                let step = step.value as i64;
                let occupants = dorm
                    .filter(|_| cleaned.contains("该宿舍内每有"))
                    .map_or(ctx.dorm_occupants, |dorm| dorm.occupants);
                if step <= 0 || occupants <= 0 {
                    continue;
                }
                add_scaled_production(&mut out, cleaned, |value| value * occupants / step);
                continue;
            }
            if let Some(pos) = cleaned.find("当前宿舍每级提供") {
                let step = some_or!(first_number_after(cleaned, pos), continue);
                let level = dorm.map_or(ctx.dorm_level_sum, |dorm| dorm.level);
                for tag in resource_tags(cleaned) {
                    let gain = (step.value as i64) * level;
                    if gain != 0 {
                        *out.entry(tag.to_string()).or_insert(0) += gain;
                    }
                }
                continue;
            }
            let mood = if let Some(pos) = cleaned.find("当自身心情大于") {
                Some((pos, true))
            } else {
                cleaned.find("当自身心情处于").map(|pos| (pos, false))
            };
            if let Some((pos, greater)) = mood {
                let threshold = some_or!(first_number_in_any_tag_after(cleaned, pos), continue);
                let ap = some_or!(self_ap, continue);
                let need = ((threshold.value as i64) * MOOD_AP_PER_POINT) as f64;
                let ok = if greater { ap > need } else { ap <= need };
                if !ok {
                    continue;
                }
                for tag in resource_tags(cleaned) {
                    if let Some(value) = value_for_tag(cleaned, tag) {
                        *out.entry(tag.to_string()).or_insert(0) += value as i64;
                    }
                }
                continue;
            }
            // 带百分号的数值是加成，不能计入资源产出。
            for tag in resource_tags(cleaned) {
                let pos = resource_tag_position(cleaned, tag);
                let value = pos
                    .and_then(|pos| first_number_after(cleaned, pos))
                    .filter(|number| !number.has_percent)
                    .or_else(|| pos.and_then(|pos| number_before(cleaned, pos)))
                    .filter(|number| !number.has_percent);
                if let Some(number) = value {
                    *out.entry(tag.to_string()).or_insert(0) += number.value as i64;
                }
            }
        }
    }
    out
}
