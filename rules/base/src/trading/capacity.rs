use super::*;

fn direct_order_limit_points(description: &str) -> Option<i64> {
    let (_, rest) = description.split_once("订单上限")?;
    let tag = rest
        .find("<@cc.vup>")
        .map(|p| (p, "<@cc.vup>"))
        .or_else(|| rest.find("<@cc.vdown>").map(|p| (p, "<@cc.vdown>")));
    if let Some((start, tag)) = tag {
        let tail = &rest[start + tag.len()..];
        tail[..tail.find('<')?].trim().parse().ok()
    } else {
        first_signed_number(rest)
    }
}

pub(crate) fn named_order_limit(buff: &ActiveBuff) -> Option<(&str, i64)> {
    if !buff.buff_id.starts_with("control_meeting&ord") {
        return None;
    }
    let (_, clause) = buff.description.split_once("；当<@cc.kw>")?;
    let (name, _) = clause.split_once("</>入驻贸易站时")?;
    Some((name, direct_order_limit_points(clause)?))
}

pub(crate) fn static_order_limit(buff: &ActiveBuff, level: i64) -> Option<i64> {
    let id = buff.buff_id.as_str();
    let desc = buff.description.as_str();
    if id.starts_with("trade_ord_limit_count")
        || id.starts_with("trade_ord_limit_diff")
        || id.starts_with("trade_ord_spd_variable")
        || !desc.contains("订单上限")
    {
        None
    } else if id.starts_with("trade_ord_limit&trade&lv") {
        Some(number_after(desc, "每级").unwrap_or(0).saturating_mul(level))
    } else {
        Some(direct_order_limit_points(desc).unwrap_or(0))
    }
}

/// 固定站级、座位和干员练度时，任意合法排班的订单上限及新单龙门币收益上界。
/// 使用已启用业务时钟的技能选档。导入的库存、已锁定订单和未刷新上限由调用者另计。
pub fn order_envelope(
    package: &Package,
    state: &mut PlayerState,
    constants: &TradingConstants,
    level: i64,
    seats: usize,
) -> Option<(i64, i64)> {
    crate::accrue::building_clock(state)?;
    if !(1..=3).contains(&level) || constants.gold_rate <= 0 {
        return None;
    }
    let mut traders = Vec::new();
    let mut control = Vec::new();
    let mut gains = TradeOrderTraits::default();
    for inst in state.object_keys(&["troop", "chars"])? {
        let operator = Operator::read(state, &inst)?;
        let skills = |room| operator.buffs(package, room, false);
        // 放宽同站条件和同组互斥，动态降上限与负加成均不计。
        let mut bonus = 0_i64;
        for buff in skills("TRADING") {
            gains.apply_gain_buff(&buff);
            bonus = bonus.checked_add(static_order_limit(&buff, level).unwrap_or(0).max(0))?;
        }
        control.extend(skills("CONTROL").into_iter().filter(|buff| {
            named_order_limit(buff).is_some() || crate::mood::control_trade_limit(buff) > 0
        }));
        traders.push((operator.id, bonus));
    }
    // 假设所有正向中枢技能可同时启用。指定干员的全房最大值也可按匹配人数累加。
    for (id, bonus) in &mut traders {
        for buff in &control {
            if let Some((name, value)) = named_order_limit(buff) {
                if room_has_name(package, std::slice::from_ref(id), name) {
                    *bonus = bonus.checked_add(value.max(0))?;
                }
            } else if crate::mood::matches_described_faction(package, id, &buff.description) {
                *bonus = bonus.checked_add(crate::mood::control_trade_limit(buff))?;
            }
        }
    }
    traders.sort_unstable_by_key(|&(_, bonus)| std::cmp::Reverse(bonus));
    let limit = traders.into_iter().take(seats).try_fold(
        constants.order_limit(level),
        |sum, (_, bonus)| sum.checked_add(bonus),
    )?;

    // 导入的计时中订单可能走非固定分支，特殊单同时覆盖固定收益和按汇率结算。
    let rate = constants.gold_rate;
    let mut gain = PEPE_FIXED_GAIN
        .max(CLOSURE_FIXED_GAIN)
        .max(rate.checked_mul(3)?);
    for &(count, _) in DISTRIBUTION
        .into_iter()
        .chain([
            WARMUP_ALPHA_DISTRIBUTION,
            WARMUP_ALPHA_ALPHA_DISTRIBUTION,
            WARMUP_BETA_DISTRIBUTION,
        ])
        .flatten()
    {
        let value = if count < 4 {
            count.checked_add(gains.against_extra)?.checked_mul(rate)?
        } else {
            count.checked_mul(rate)?.checked_add(gains.long_bonus)?
        };
        gain = gain.max(value);
    }
    Some((limit, gain))
}

pub(crate) fn apply_trade_limit_projection(
    state: &mut PlayerState,
    slots: &[RoomSlot],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    char_ids: &HashMap<i64, String>,
    package: &Package,
    control: Option<&crate::mood::ControlProjection>,
) -> RuleResult<usize> {
    let Some(constants) = ProductionTables::load(package).trading else { return Ok(0); };
    let central_order_buffs: Vec<_> = if crate::accrue::building_clock(state).is_some()
        || crate::mood::control_static_skill_scope_enabled(state)
    {
        slots
            .iter()
            .filter(|slot| slot.room_type == "CONTROL")
            .flat_map(|slot| &slot.members)
            .filter_map(|inst| active.get(inst))
            .flatten()
            .filter_map(named_order_limit)
            .collect()
    } else {
        Vec::new()
    };
    let mut written = 0;
    for RoomSlot { slot_id, room_type, level, members } in slots {
        if room_type != "TRADING" {
            continue;
        }
        let room_chars: Vec<String> = members
            .iter()
            .filter_map(|inst| char_ids.get(inst).cloned())
            .collect();
        let mut bonus = central_order_buffs
            .iter()
            .filter(|(name, _)| room_has_name(package, &room_chars, name))
            .map(|(_, bonus)| *bonus)
            .max()
            .unwrap_or(0);
        bonus = bonus.saturating_add(
            control
                .and_then(|projection| projection.room_products.get(slot_id))
                .map_or(0, |room| room.order_limit),
        );
        for inst in members {
            let Some(buffs) = active.get(inst) else {
                continue;
            };
            // 同组取最高只在单名干员内生效；不同干员的同族 +5 必须跨人求和。
            let mut best: BTreeMap<String, i64> = BTreeMap::new();
            for buff in buffs {
                let id = buff.buff_id.as_str();
                let desc = buff.description.as_str();
                let Some(mut value) = static_order_limit(buff, *level) else {
                    continue;
                };
                if desc.contains("当与") {
                    let matched = keyword_after(desc, "当与")
                        .is_some_and(|name| room_has_name(package, &room_chars, name));
                    if !matched {
                        value = 0;
                    }
                }
                let group = buff_group_key(id).to_string();
                let entry = best.entry(group).or_insert(i64::MIN);
                // 同组多档（如锏 +20%/-2 与 +25%/-6）按绝对增量取最高档；
                // 若按有符号最大值会比较成 -2，反而选错低档。
                if *entry == i64::MIN || value.abs() > entry.abs() {
                    *entry = value;
                }
            }
            bonus = bonus.saturating_add(
                best.values()
                    .copied()
                    .filter(|value| *value != i64::MIN)
                    .sum::<i64>(),
            );
        }
        let limit = constants.order_limit(*level).saturating_add(bonus).max(1);
        let base = ["building", "rooms", "TRADING", slot_id.as_str(), "buff"];
        let limit_path: Vec<&str> = base.iter().copied().chain(["limit"]).collect();
        if state.get_i64(&limit_path).unwrap_or(i64::MIN) != bonus {
            state.set_i64(&limit_path, bonus)?;
            written += 1;
        }
        let stock_path = tr_path(slot_id, "stockLimit");
        if state.get_i64(&stock_path).unwrap_or(i64::MIN) != limit {
            state.set_i64(&stock_path, limit)?;
            written += 1;
        }
    }
    Ok(written)
}
