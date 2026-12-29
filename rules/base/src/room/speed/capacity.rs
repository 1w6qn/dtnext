use super::*;

fn capacity_points(description: &str) -> Option<i64> {
    let (_, rest) = description.split_once("仓库容量上限")?;
    first_signed_number(rest)
}

fn warehouse_capacity_speed_value(buff: &ActiveBuff, capacities: &[i64]) -> Option<f64> {
    let description = &buff.description;
    let gains = capacities.iter().copied().filter(|&value| value > 0);
    if buff.family().is("manu_prod_spd_variable3") {
        let text = description.strip_prefix("进驻制造站时，当前制造站内干员根据自身提升的仓库容量提供一定的生产力。提升")?;
        let (cutoff, text) = vup_value(text)?;
        let (low, text) = vup_value(text.strip_prefix("格以下的，每格仓库容量提供")?)?;
        let (above_cutoff, text) = vup_value(text.strip_prefix("生产力；提升大于")?)?;
        let (high, text) = vup_value(text.strip_prefix("格的，每格仓库容量提供")?)?;
        if cutoff != above_cutoff || !cutoff.bytes().all(|byte| byte.is_ascii_digit())
            || text != "生产力（无法与<$cc.m.var1><@cc.rem>回收利用</></>叠加，且优先生效）"
        {
            return None;
        }
        let cutoff = cutoff.parse::<i64>().ok()?;
        let low = positive_percent(low)?;
        let high = positive_percent(high)?;
        return Some(gains.map(|gain| {
            let rate = if gain > cutoff { high } else { low };
            gain as f64 * rate
        }).sum());
    }
    let anchor = description.find("每格仓库容量")?;
    Some(gains.sum::<i64>() as f64 * percent_after(description, anchor)?)
}

fn scale_capacity(description: &str, value: i64, members: i64, bottles: i64) -> i64 {
    if description.contains("乌萨斯特饮") {
        let step = number_after(description, "每有").unwrap_or(1).max(1);
        value.saturating_mul(bottles.max(0) / step)
    } else if description.contains("每个当前制造站内干员") {
        value.saturating_mul(members.max(0))
    } else {
        value
    }
}

fn member_capacity_bonus(
    inst: i64,
    buffs: &[ActiveBuff],
    members: i64,
    pool: &HashMap<String, i64>,
    context: &RoomMemberContext<'_>,
) -> Option<i64> {
    let mut best = HashMap::<&str, i64>::new();
    let bottles = pool.get("bd_tachanka").copied().unwrap_or(0);
    for buff in buffs {
        let desc = buff.description.as_str();
        let group = buff_group_key(&buff.buff_id);
        let drop_capacity = context.elapsed && group == "manu_prod_spd_addition&cost";
        let skill_limit = buff.buff_id.starts_with("manu_skill_limit");
        if !desc.contains("仓库容量上限") && !skill_limit && !drop_capacity {
            continue;
        }
        if desc.contains("技能为自身") && !(context.elapsed && skill_limit) {
            continue;
        }
        if !buff_targets_match(&buff.targets, context.formula_type) {
            continue;
        }
        let value = if drop_capacity {
            if mood_drop(context, inst) > number_after(desc, "大于")? as f64 {
                number_after(desc, "仓库容量")?
            } else {
                0
            }
        } else if context.elapsed && skill_limit {
            manufacture_skill_capacity_value(desc, context)?
        } else if skill_limit {
            let count = room_skill_class_count(context, "cc.sk.manu2")?;
            number_after(desc, "自身")
                .unwrap_or(0)
                .saturating_mul(count)
        } else {
            some_or!(capacity_points(desc), continue)
        };
        let value = scale_capacity(desc, value, members, bottles);
        match best.get(group).copied() {
            Some(previous) if value.abs() <= previous.abs() => {}
            _ => {
                best.insert(group, value);
            }
        }
    }
    Some(best.values().copied().sum())
}

pub(super) fn manufacture_warehouse(
    members: &[i64],
    pool: &HashMap<String, i64>,
    context: &RoomMemberContext<'_>,
) -> Option<(i64, f64)> {
    let mut capacities = Vec::with_capacity(members.len());
    let mut conversion = None;
    for inst in members {
        let buffs = context.active.get(inst)?;
        capacities.push(member_capacity_bonus(
            *inst,
            buffs,
            members.len() as i64,
            pool,
            context,
        )?);
        for buff in buffs {
            match buff.family().as_str() {
                "manu_prod_spd_variable3" => conversion = Some(buff),
                "manu_prod_spd_variable" if conversion.is_none() => conversion = Some(buff),
                _ => {}
            }
        }
    }
    let speed = match conversion {
        Some(buff) => warehouse_capacity_speed_value(buff, &capacities)?,
        None => 0.0,
    };
    Some((capacities.iter().sum(), speed))
}

pub(super) fn largest_sum(mut values: Vec<i64>, seats: usize) -> Option<i64> {
    values.sort_unstable_by(|a, b| b.cmp(a));
    values.into_iter().take(seats).try_fold(0_i64, i64::checked_add)
}

/// 允许所有命中派系的干员同时进驻中枢。当前包其余特饮词条只消费或判断数量。
fn bottle_bound(package: &Package, roster: &[String], buff: &ActiveBuff) -> Option<i64> {
    let desc = &buff.description;
    // 只支持单处引用的固定产出和中枢派系计数。遇到其他可变来源，不能用空上下文估计。
    if desc.matches("bd_tachanka").count() != 1
        || [
            "转化为", "宿舍和活动室以外", "每个招募位", "宿舍内每有", "当前宿舍每级提供",
            "当自身心情大于", "当自身心情处于",
        ].iter().any(|phrase| desc.contains(*phrase))
    {
        return None;
    }
    let mut ctx = crate::resource_points::ResourcePointCtx::default();
    if desc.contains("名<$cc.") || desc.contains("中枢内每有") {
        let (_, tail) = desc.split_once("中枢内每有")?;
        if desc.contains(['；', ';']) || desc.contains("，同时") {
            return None;
        }
        let term = description_term_id(tail)?;
        ctx.control_factions.insert(term.to_owned(), term_count(roster, package, term));
    }
    let points = crate::resource_points::resource_point_produce(std::slice::from_ref(buff), &ctx, None);
    Some(points.get("bd_tachanka").copied().unwrap_or(0).max(0))
}

/// 每名干员按命中的不同技能组计数，允许标准化转换始终生效。
pub(super) fn skill_count_bound(
    package: &Package,
    workers: &[Vec<ActiveBuff>],
    term: &str,
    seats: usize,
) -> Option<i64> {
    largest_sum(skill_counts(package, workers, term, true)?, seats)
}

pub(super) fn skill_counts(
    package: &Package,
    workers: &[Vec<ActiveBuff>],
    term: &str,
    convert: bool,
) -> Option<Vec<i64>> {
    let mut names: HashSet<_> = term_member_names(package, term).into_iter().collect();
    if convert && term == "cc.sk.manu1" {
        names.extend(term_member_names(package, "cc.sk.manu2"));
        names.extend(term_member_names(package, "cc.sk.manu3"));
    }
    let mut counts = Vec::new();
    for buffs in workers {
        let mut groups = HashSet::new();
        for buff in buffs {
            let name = package.record(crate::trading::BUILDING_TABLE, "Buffs", &buff.buff_id)?
                .str("BuffName")?;
            if names.contains(name) {
                groups.insert(buff_group_key(&buff.buff_id));
            }
        }
        counts.push(i64::try_from(groups.len()).ok()?);
    }
    Some(counts)
}

/// 当前时间轴、固定房型与干员养成下，任意制造配方新投影的 buff.capacity 上界。
/// 每人仅能驻扎一处。忽略配方限制、负贡献和涣散，独立放宽每项技能的触发条件。
/// 旧投影可能在求值失败时保留，调用方须另取其与本上界的最大值。
pub fn manufacture_capacity_bonus_bound(
    package: &Package,
    state: &mut PlayerState,
    seats: usize,
) -> Option<i64> {
    crate::accrue::building_clock(state)?;
    let members = i64::try_from(seats).ok()?;
    let rooms: HashSet<_> = state.object_rows(&["building", "roomSlots"])
        .into_iter()
        .flatten()
        .filter_map(|(_, row)| row.get_str("roomId").map(|room| room.into_owned()))
        .collect();
    let mut roster = Vec::new();
    let mut workers = Vec::new();
    let mut sources = Vec::new();
    for key in state.object_keys(&["troop", "chars"])? {
        let Some(operator) = Operator::read(state, &key) else { continue };
        for room in &rooms {
            let buffs = operator.buffs(package, room, false);
            sources.extend(buffs.iter().filter(|b| b.description.contains("bd_tachanka")).cloned());
            if room == "MANUFACTURE" && !buffs.is_empty() {
                workers.push(buffs);
            }
        }
        roster.push(operator.id);
    }
    let bottles = sources.iter().try_fold(0_i64, |sum, buff| {
        sum.checked_add(bottle_bound(package, &roster, buff)?)
    })?;
    let mut bounds = Vec::new();
    for buffs in &workers {
        let mut best = HashMap::<&str, i64>::new();
        for buff in buffs {
            let desc = &buff.description;
            let group = buff_group_key(&buff.buff_id);
            let value = if group == "manu_prod_spd_addition&cost" {
                number_after(desc, "仓库容量")?
            } else if buff.buff_id.starts_with("manu_skill_limit") {
                let (term, per_skill) = manufacture_capacity_term(desc)?;
                per_skill.checked_mul(skill_count_bound(package, &workers, term, seats)?)?
            } else if let Some(fixed) = capacity_points(desc) {
                fixed
            } else {
                continue;
            };
            let bound = scale_capacity(desc, value, members, bottles);
            let entry = best.entry(group).or_default();
            *entry = (*entry).max(bound);
        }
        bounds.push(best.into_values().try_fold(0_i64, i64::checked_add)?);
    }
    largest_sum(bounds, seats)
}
