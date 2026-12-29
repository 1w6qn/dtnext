use super::*;

pub(super) fn same_room_named_speed_value(description: &str, context: &RoomMemberContext<'_>) -> Option<f64> {
    let (base, target, effect) = if let Some(rest) = description.strip_prefix("进驻制造站时，当与")
    {
        let (target, effect) = rest.split_once("在同一个制造站时，")?;
        let effect = effect
            .strip_prefix("<@cc.kw>作战记录</>类配方的生产力")
            .or_else(|| effect.strip_prefix("<@cc.kw>贵金属</>类配方的生产力"))?;
        (0.0, target, effect)
    } else {
        let rest = description.strip_prefix("进驻贸易站时，订单获取效率")?;
        let (base, rest) = vup_value(rest)?;
        let base = positive_percent(base)?;
        if rest.is_empty() {
            return Some(base);
        }
        let (target, effect) = rest
            .strip_prefix("；当与")?
            .split_once("在同一个贸易站时，")?;
        (base, target, effect.strip_prefix("订单获取效率额外")?)
    };
    let (value, "") = vup_value(effect)? else {
        return None;
    };
    let extra = positive_percent(value)?;
    let name = target.strip_prefix("<@cc.kw>")?.strip_suffix("</>")?;
    let count = if let Some(term) = name.strip_prefix("<$cc.") {
        let (term, label) = term.split_once('>')?;
        let label = label.strip_suffix("</>")?;
        let names = term_member_names(context.package, &format!("cc.{term}"));
        if !names.iter().any(|name| name == label) {
            return None;
        }
        named_member_count(context.room_chars, context.package, &names)?
    } else if !name.is_empty() && !name.contains('<') {
        named_member_count(context.room_chars, context.package, &[name])?
    } else {
        return None;
    };
    Some(base + if count > 0 { extra } else { 0.0 })
}

fn rooms_with_term(
    context: &RoomMemberContext<'_>,
    term_id: &str,
    exclude_activity_room: bool,
) -> i64 {
    context
        .slots
        .iter()
        .filter(|slot| !exclude_activity_room || slot.room_type != "PRIVATE")
        .filter(|slot| {
            let chars = slot.members
                .iter()
                .filter_map(|inst| context.stationed.get(inst));
            term_count(chars, context.package, term_id) > 0
        })
        .count() as i64
}

// 中枢技能同时提及多个房间时，依次匹配，控制中枢最后考虑。
const SKILL_ROOMS: &[(&str, &str)] = &[
    ("制造站", "MANUFACTURE"),
    ("贸易站", "TRADING"),
    ("会客室", "MEETING"),
    ("发电站", "POWER"),
    ("宿舍", DORMITORY_ROOM),
    ("办公室", "HIRE"),
    ("训练室", "TRAINING"),
    ("加工站", "WORKSHOP"),
    ("控制中枢", "CONTROL"),
];

pub(crate) fn room_name_to_type(text: &str) -> Option<&'static str> {
    SKILL_ROOMS.iter().find_map(|&(name, room)| text.contains(name).then_some(room))
}

fn name_in_work_place(context: &RoomMemberContext<'_>, name: &str, rooms: &[&str]) -> bool {
    context.slots.iter().any(|slot| {
        rooms.contains(&slot.room_type.as_str())
            && slot.members.iter().any(|inst| {
                context
                    .stationed
                    .get(inst)
                    .and_then(|char_id| character_name(context.package, char_id))
                    == Some(name)
            })
    })
}

/// 具名组合技能检查进驻；训练室条件只接受协助位。
pub(super) fn stationed_name(context: &RoomMemberContext<'_>, name: &str, room: Option<&str>) -> bool {
    context.slots.iter().any(|slot| {
        if room.map_or(slot.room_type == "PRIVATE", |room| slot.room_type != room) {
            return false;
        }
        slot.members.iter().any(|inst| {
            (room != Some("TRAINING") || context.training_helpers.contains(inst))
                && context
                    .stationed
                    .get(inst)
                    .and_then(|char_id| character_name(context.package, char_id))
                    == Some(name)
        })
    })
}

pub(super) fn partner_speed_value(
    family: &str,
    desc: &str,
    inst: i64,
    context: &RoomMemberContext<'_>,
) -> Option<f64> {
    let (base, matched, extra) = match family {
        "power_rec_spd_ext&faction" | "power_rec_spd_ext&tag" => {
            let term = description_term_id(desc)?;
            let others = context
                .slots
                .iter()
                .filter(|slot| slot.room_type == "POWER")
                .flat_map(|slot| &slot.members)
                .filter(|other| **other != inst)
                .filter_map(|other| context.stationed.get(other));
            (
                0.0,
                term_count(others, context.package, term) > 0,
                percent_after(desc, desc.find("则")?)?,
            )
        }
        "power_rec_spd_P" | "power_rec_spd_P2" | "hire_spd_cost&char" => {
            let Some((base, condition)) = desc.split_once("如果") else {
                return parse_percent_values(desc).first().copied();
            };
            let name = keyword_after(condition, "")?;
            let room = [
                ("控制中枢", "CONTROL"),
                ("制造站", "MANUFACTURE"),
                ("训练室协助位", "TRAINING"),
            ]
            .into_iter()
            .find(|(label, _)| condition.contains(label))?
            .1;
            (
                parse_percent_values(base).first().copied().unwrap_or(0.0),
                stationed_name(context, name, Some(room)),
                percent_after(condition, condition.find("则")?)?,
            )
        }
        "trade_ord_spd&par" if context.trade_partner_presence => {
            let (base, condition) = desc.split_once("；当前贸易站内存在")?;
            let term = description_term_id(condition)?;
            (
                parse_percent_values(base).first().copied()?,
                term_count(context.room_chars, context.package, term) > 0,
                percent_after(condition, condition.find("订单获取效率额外")?)?,
            )
        }
        "trade_ord_spd_ext" => {
            let (base, condition) = desc.split_once("；当")?;
            let name = keyword_after(condition, "")?;
            (
                parse_percent_values(base).first().copied()?,
                stationed_name(context, name, None),
                percent_after(condition, condition.find("订单获取效率额外")?)?,
            )
        }
        "trade_ord_spd&cost_P" => (
            0.0,
            named_member_count(
                context.room_chars,
                context.package,
                &[keyword_after(desc, "当与")?],
            )? > 0,
            *parse_percent_values(desc).first()?,
        ),
        _ => return None,
    };
    Some(base + if matched { extra } else { 0.0 })
}

pub(super) fn conditional_speed_value(
    description: &str,
    context: &RoomMemberContext<'_>,
) -> Option<f64> {
    let percentages = parse_percent_values(description);
    let first = percentages.first().copied().unwrap_or(0.0);
    let extra = percentages.get(1).copied().unwrap_or(0.0);
    if description.contains("<$cc.sk.") && description.contains("为自身") {
        let count = room_skill_class_count(context, description_cc_tag(description)?)?;
        return Some(first * count as f64);
    }
    if description.contains("订单获取效率")
        && description.contains("全部归零")
        && description.contains("每人为自身")
    {
        return Some(first * context.room_chars.len().saturating_sub(1) as f64);
    }
    if description.contains("入驻") && description.contains("工作场所") {
        let rooms: Vec<_> = term_member_names(context.package, description_cc_tag(description)?)
            .iter()
            .filter_map(|label| room_name_to_type(label))
            .collect();
        let mut matched = HashSet::new();
        for name in keyword_texts(description) {
            if name != "工作场所" && name_in_work_place(context, name, &rooms) {
                matched.insert(name);
            }
        }
        return Some(first + extra * matched.len() as f64);
    }
    if description.contains("贸易站内除自身以外每名处于工作状态的干员") {
        let others = context.working_room_chars.len().saturating_sub(1) as f64;
        return Some(first * others);
    }
    if description.contains("每有一个") && description.contains("干员进驻贸易站") {
        let term = description_term_id(description)?;
        let count = term_count(context.room_chars, context.package, term);
        return Some(first * count as f64);
    }
    if description.contains("同个贸易站中每有") {
        let term = description_term_id(description)?;
        let count = term_count(context.room_chars, context.package, term);
        let mut value = first * count as f64;
        if description.contains("当与") {
            if let Some(name) = keyword_after(description, "当与") {
                if room_has_name(context.package, context.room_chars, name) {
                    value += extra;
                }
            }
        }
        return Some(value);
    }
    if description.contains("会客室每级") {
        let cap = percentages.get(2).copied().unwrap_or(f64::INFINITY);
        return Some((first + extra * context.meeting_level_sum as f64).min(cap));
    }
    if description.contains("制造站每有") && description.contains("配方") {
        return Some(first + extra * context.formula_type_count as f64);
    }
    if description.contains("每有一间") && description.contains("设施") {
        let term = description_term_id(description)?;
        let rooms = rooms_with_term(
            context,
            term,
            context.activity_room_exclusion && description.contains("活动室"),
        );
        let cap = number_after(description, "最多").unwrap_or(rooms).max(0);
        let rooms = rooms.min(cap) as f64;
        let base = percent_before(description, description.find("每有一间")?);
        let per = if base > 0.0 { extra } else { first };
        return Some(base + per * rooms);
    }
    if description.contains("当与")
        && (description.contains("同一个制造站") || description.contains("同一个贸易站"))
    {
        let matched = if let Some(term) = description_term_id(description) {
            term_count(context.room_chars, context.package, term) > 0
        } else if let Some(name) = keyword_after(description, "当与") {
            room_has_name(context.package, context.room_chars, name)
        } else {
            false
        };
        return Some(first + if matched { extra } else { 0.0 });
    }
    let personnel_count = description.find("每有").filter(|&every| {
        let tail = &description[every..];
        tail.find("干员")
            .is_some_and(|role| tail[..role].contains("名"))
    });
    if let Some(anchor) = personnel_count.filter(|_| description.contains("基建内")) {
        let count = capped_stationed_count(
            context.slots, context.stationed, context.package, description, context.activity_room_exclusion,
        )?;
        return Some(percent_before(description, anchor) + percent_after(description, anchor)? * count as f64);
    }
    None
}

pub(crate) fn capped_stationed_count(
    slots: &[RoomSlot],
    char_ids: &HashMap<i64, String>,
    package: &Package,
    description: &str,
    exclude_activity_room: bool,
) -> Option<i64> {
    let term = description_term_id(description)?;
    let count = stationed_term_count_scoped(slots, char_ids, package, term, exclude_activity_room);
    let others = count - i64::from(description.contains("除自身以外"));
    Some(others.max(0).min(number_after(description, "最多")?))
}
