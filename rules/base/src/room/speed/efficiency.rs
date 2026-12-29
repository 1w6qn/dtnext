use super::capacity::manufacture_warehouse;
use super::conditions::{
    conditional_speed_value, partner_speed_value, same_room_named_speed_value,
};
use super::training::training_speed_value;
use super::*;

/// variable2 技能只计入同屋干员的固定效率。
enum SkillSpeed {
    Fixed(f64),
    Variable(f64),
}

pub(super) struct RoomEfficiency<'a> {
    pub(super) members: &'a [i64],
    pub(super) families: &'a [&'a str],
    pub(super) pool: &'a HashMap<String, i64>,
    pub(super) dorm_levels: i64,
    pub(super) room_gold: i64,
    pub(super) facility: FacilityCounts,
    pub(super) extra_recruit_slots: i64,
    pub(super) trade_order_limit: i64,
    pub(super) trade_stock: i64,
    pub(super) trade_stock_limit: i64,
    pub(super) warmup_secs: &'a HashMap<i64, i64>,
    pub(super) context: &'a RoomMemberContext<'a>,
}

impl<'a> RoomEfficiency<'a> {
    fn applies(&self, buff: &ActiveBuff) -> bool {
        self.families.iter().any(|family| buff.buff_id.starts_with(family))
    }

    fn skill(&self, inst: i64, buff: &ActiveBuff) -> Option<SkillSpeed> {
        use SkillSpeed::{Fixed, Variable};
        let id = buff.buff_id.as_str();
        let group = buff_group_key(id);
        let desc = buff.description.as_str();
        let elapsed = self.context.elapsed.then_some(self.context);
        let warmup = self.warmup_secs.get(&inst).copied().unwrap_or(0);
        let partner = || elapsed.and_then(|context| partner_speed_value(group, desc, inst, context));
        let speed = match (elapsed, group) {
            (_, "power_rec_drone") => Fixed(drone_capacity_speed(desc, self.context.labor_capacity)?),
            (Some(context), group) if group.starts_with("train_spd") => {
                // 训练目标缺失时必须清除旧速度。
                Variable(training_speed_value(buff, context, self.pool).unwrap_or_default())
            }
            (Some(context), "manu_prod_spd_train&lv") => {
                Variable(training_room_speed_value(desc, context.training_room_level?)?)
            }
            (_, "manu_prod_bd") => Fixed(percent_before(desc, desc.find('每')?)),
            (_, "manu_prod_spd_bd_n1" | "trade_ord_spd_bd_n1" | "hire_spd_bd_n1"
                | "hire_spd_bd_n1_n1") if !desc.contains('%') => Fixed(0.0),
            (Some(context), "manu_formula_spd_P") => {
                Fixed(trading_partner_formula_speed(buff, context)?)
            }
            (Some(context), "manu_prod_spd&fraction") => Variable(manufacture_member_speed_value(desc, context)?),
            (Some(context), "manu_token_prod_spd") => {
                let term = description_term_id(desc)?;
                let stationed = context.slots.iter()
                    .filter(|slot| slot.room_type == "POWER")
                    .flat_map(|slot| &slot.members)
                    .filter_map(|inst| context.stationed.get(inst));
                let step = number_after(desc, "每有")?.max(1);
                let count = term_count(stationed, context.package, term);
                Variable(if buff_targets_match(&buff.targets, context.formula_type) {
                    percent_after(desc, 0)? * (count / step) as f64
                } else {
                    0.0
                })
            }
            (Some(context), "manu_prod_spd_addition&cost" | "manu_prod_spd_reduce") => {
                let drop = mood_drop(context, inst);
                let percents = parse_percent_values(desc);
                let base = *percents.first()?;
                Fixed(if group == "manu_prod_spd_reduce" {
                    let step = number_after(desc, "每有")?.max(1) as f64;
                    base + (drop / step).floor() * percents.get(1)?
                } else if drop > number_after(desc, "大于")? as f64 {
                    base
                } else {
                    0.0
                })
            }
            (Some(context), "manu_skill_spd1") => Fixed(manufacture_skill_speed_value(desc, context)?),
            (Some(context), "manu_prod_spd_double" | "trade_ord_spd&multiPar") => {
                Fixed(same_room_named_speed_value(desc, context)?)
            }
            _ if id.starts_with("trade_ord_limit_count") || id.starts_with("trade_ord_limit_diff") => {
                Variable(order_state_speed_value(id, desc, self.trade_stock, self.trade_stock_limit)?)
            }
            _ if trade_limit_speed_family(id) => Variable(trade_limit_speed_value(id, desc, self.trade_order_limit)?),
            _ if facility_family(id) => {
                let outside_gold = group == "manu_prod_spd&trade" && elapsed.is_some_and(|c| {
                    c.manufacture_trade_gold_scope && c.formula_type != Some("M_GOLD")
                });
                Variable(if outside_gold { 0.0 } else { facility_count_value(desc, &self.facility)? })
            }
            _ => {
                if let Some(value) = partner().or_else(|| ramp_speed_value(desc, warmup))
                    .or_else(|| conditional_speed_value(desc, self.context))
                {
                    Fixed(value)
                } else if id.starts_with("hire_spd&clue2") {
                    // 此族的后半句只提升特定阵营线索概率。
                    let contact = desc.split_once("每产生")?.0;
                    if !contact.contains("人脉资源的联络速度") {
                        return None;
                    }
                    Fixed(percent_after(contact, 0)?)
                } else if count_based(desc) {
                    Variable(count_scaled_value(
                        desc, self.pool, self.dorm_levels, self.room_gold, self.extra_recruit_slots,
                        self.context.multi_resource_speed,
                    )?)
                } else {
                    Fixed(parse_percent_values(desc).iter().sum())
                }
            }
        };
        Some(speed)
    }

    pub(super) fn member(&self, inst: i64) -> Option<(f64, f64, f64)> {
        // 按组名固定浮点求和顺序，避免临界值随哈希种子变化。
        let mut facility = BTreeMap::new();
        let mut normal = BTreeMap::new();
        let mut fixed = BTreeMap::new();
        for buff in self.context.active.get(&inst)?.iter().filter(|buff| self.applies(buff)) {
            let id = buff.buff_id.as_str();
            if station_scaled_family(id)
                || matches!(buff.family().as_str(), "manu_prod_spd_variable" | "manu_prod_spd_variable3")
                || (id.starts_with("manu_token_prod_spd") && !self.context.elapsed)
            {
                continue;
            }
            let (value, fixed_value) = match self.skill(inst, buff)? {
                SkillSpeed::Fixed(value) => (value, value),
                SkillSpeed::Variable(value) => (value, 0.0),
            };
            let matches = buff_targets_match(&buff.targets, self.context.formula_type);
            let excluded = !matches && (id.starts_with("manu_formula_spd")
                || id.starts_with("manu_prod_spd_double") || id.starts_with("manu_prod_cost_min"))
                && self.context.elapsed && self.context.manufacture_formula_speed_scope;
            let group = buff_group_key(id);
            let record = |best: &mut BTreeMap<&'a str, f64>, value| {
                let entry = best.entry(group).or_insert(value);
                if value > *entry {
                    *entry = value;
                }
            };
            let normal_value = if excluded { 0.0 } else { value };
            if facility_family(id) {
                record(&mut facility, normal_value);
            } else {
                record(&mut normal, normal_value);
                if matches {
                    record(&mut fixed, fixed_value);
                }
            }
        }
        Some((facility.values().sum(), normal.values().sum(), fixed.values().sum()))
    }

    fn contributions(&self, zeroing: bool, zeroers: &[bool]) -> Option<(f64, f64, Vec<f64>)> {
        let mut facility = 0.0;
        let mut normal = 0.0;
        let mut fixed = Vec::with_capacity(self.members.len());
        for (&inst, &zeroer) in self.members.iter().zip(zeroers) {
            let (facility_value, normal_value, fixed_value) = self.member(inst)?;
            facility += facility_value;
            if !zeroing || zeroer {
                normal += normal_value;
            }
            fixed.push(fixed_value);
        }
        Some((facility, normal, fixed))
    }

    pub(super) fn evaluate(mut self, base: f64, central_bonus: f64, abyssal_bonus: f64) -> Option<RoomSpeed> {
        let (capacity, warehouse_speed) = manufacture_warehouse(self.members, self.pool, self.context)?;
        let mut zeroers = Vec::with_capacity(self.members.len());
        for inst in self.members {
            zeroers.push(self.context.active.get(inst)?.iter().any(|buff| {
                self.applies(buff) && zeroes_others(&buff.description)
            }));
        }
        let zeroing = zeroers.contains(&true);
        let (mut facility, mut normal, fixed) = self.contributions(zeroing, &zeroers)?;
        if !zeroing {
            normal += warehouse_speed;
        }
        // 集群狩猎优先于配合意识，自动化系列的归零优先于集群狩猎。
        let station_bonus = if abyssal_bonus > 0.0 && !zeroing {
            abyssal_bonus
        } else {
            station_scaled_room_bonus(self.members, &fixed, zeroing, &zeroers, self.context)?
        };
        let trade_room = self.families.contains(&"trade_ord_spd");
        if trade_room {
            // 市井之道按固定效率降低订单上限，变量效率必须等最终上限确定后再算。
            let delta = trade_order_limit_delta(self.members, &fixed, station_bonus, self.context.active)?;
            self.trade_order_limit = self.trade_order_limit.saturating_add(delta);
            self.trade_stock_limit = self.trade_stock_limit.saturating_add(delta).max(1);
            if delta != 0 {
                (facility, normal, _) = self.contributions(zeroing, &zeroers)?;
            }
        }
        normal += station_bonus;
        Some(RoomSpeed {
            speed: round4(base + normal + facility + central_bonus),
            s_speed: round4(facility),
            capacity,
            zeroing,
            trade_limit: trade_room.then_some(self.trade_order_limit),
            trade_stock_limit: trade_room.then_some(self.trade_stock_limit),
        })
    }
}

fn station_scaled_room_bonus(
    members: &[i64],
    member_fixed: &[f64],
    zeroing: bool,
    zeroers: &[bool],
    context: &RoomMemberContext<'_>,
) -> Option<f64> {
    let fixed_total: f64 = member_fixed
        .iter()
        .enumerate()
        .filter(|(index, _)| !zeroing || zeroers.get(*index).copied().unwrap_or(false))
        .map(|(_, value)| value.max(0.0))
        .sum();
    let mut total = 0.0;
    for (index, inst) in members.iter().enumerate() {
        if zeroing && !zeroers.get(index).copied().unwrap_or(false) {
            continue;
        }
        let buffs = context.active.get(inst)?;
        let mut best = BTreeMap::new();
        for buff in buffs
            .iter()
            .filter(|buff| station_scaled_family(&buff.buff_id))
        {
            if !buff_targets_match(&buff.targets, context.formula_type) {
                continue;
            }
            let include_self = buff.buff_id.starts_with("trade_ord_spd_variable2");
            let base = if include_self {
                fixed_total
            } else {
                fixed_total - member_fixed.get(index).copied().unwrap_or(0.0).max(0.0)
            };
            let value = station_scaled_bonus(&buff.description, base)?;
            let group = buff_group_key(&buff.buff_id);
            let best = best.entry(group).or_insert(0.0);
            if value > *best {
                *best = value;
            }
        }
        total += best.values().sum::<f64>();
    }
    Some(total)
}
