use super::*;

pub(super) fn roll(uid: i64, inst_id: i64) -> f64 {
    let mut x = (uid as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add((inst_id as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9));
    crate::random::next_f64(&mut x)
}

fn pick_from(table: &[(i64, i64)], value: f64) -> i64 {
    crate::random::weighted_product(table, |&(_, weight)| weight, value)
        .or_else(|| table.last()).map_or(2, |&(count, _)| count)
}

pub(super) fn pick_count(rarity: i64, alpha: i64, beta: i64, value: f64) -> i64 {
    // PRTS 的暖机峰值只覆盖三级站，低等级沿用该档分布，不能抽到未解锁的订单。
    let distribution = match rarity {
        3 if beta >= 1 => WARMUP_BETA_DISTRIBUTION,
        3 if alpha >= 2 => WARMUP_ALPHA_ALPHA_DISTRIBUTION,
        3 if alpha == 1 => WARMUP_ALPHA_DISTRIBUTION,
        _ => DISTRIBUTION[(rarity - 1) as usize],
    };
    pick_from(distribution, value)
}

pub(super) fn order_seconds(count: i64) -> i64 {
    ORDER_SECONDS
        .iter()
        .find(|(gold, _)| *gold == count)
        .map(|(_, seconds)| *seconds)
        .unwrap_or(DEFAULT_ORDER_SECONDS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpecialOrder {
    Pepe,
    Closure,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct TradeOrderTraits {
    special: Option<SpecialOrder>,
    pub(super) law: bool,
    pub(super) against_extra: i64,
    pub(super) long_bonus: i64,
    force_two: bool,
    warmup_alpha: i64,
    warmup_beta: i64,
    use_order_rarity: bool,
}

impl TradeOrderTraits {
    pub(super) fn apply_gain_buff(&mut self, buff: &ActiveBuff) {
        if buff.buff_id.starts_with("trade_ord_against") {
            self.against_extra = self
                .against_extra
                .max(number_after(&buff.description, "额外").unwrap_or(0));
        } else if buff.buff_id.starts_with("trade_ord_long") {
            self.long_bonus = self
                .long_bonus
                .max(number_after(&buff.description, "龙门币收益").unwrap_or(0));
        }
    }
}

pub(super) fn trade_order_traits(
    state: &mut PlayerState,
    package: Option<&Package>,
    slot_id: &str,
) -> TradeOrderTraits {
    let package = some_or!(package, return TradeOrderTraits::default());
    let mut traits = TradeOrderTraits {
        use_order_rarity: TRADE_ORDER_RARITY.enabled(state),
        ..TradeOrderTraits::default()
    };
    let mut pepe = false;
    let mut closure = false;
    for inst in crate::room::room_members(state, slot_id) {
        let key = inst.to_string();
        let Some(operator) = Operator::read(state, &key) else { continue };
        let ap = crate::mood::read_building_ap(state, &key).unwrap_or(crate::mood::MAX_AP as f64);
        let warmup_sec = state.get_i64_or_zero(&["building", "chars", &key, "warmupSec"]);
        let buffs = operator.buffs(package, "TRADING", ap <= 0.0);
        let mut warmup_alpha = false;
        let mut warmup_beta = false;
        for buff in buffs {
            let id = buff.buff_id.as_str();
            traits.apply_gain_buff(&buff);
            if id.starts_with("trade_ord_pepe") {
                pepe = true;
            } else if id.starts_with("trade_ord_closure") {
                closure = true;
            } else if id.starts_with("trade_ord_law") {
                traits.law = true;
            } else if buff_group_key(id) == "trade_ord_spd&wt" {
                traits.force_two = true;
            } else if id.starts_with("trade_ord_wt&cost") {
                if id.contains("[01") {
                    warmup_beta = true;
                } else if id.contains("[00") {
                    warmup_alpha = true;
                }
            }
        }
        if warmup_beta && warmup_sec >= WARMUP_BETA_SECONDS {
            traits.warmup_beta += 1;
        } else if warmup_alpha && warmup_sec >= WARMUP_ALPHA_SECONDS {
            traits.warmup_alpha += 1;
        }
    }
    traits.special = if pepe {
        Some(SpecialOrder::Pepe)
    } else if closure {
        Some(SpecialOrder::Closure)
    } else {
        None
    };
    traits
}

pub(super) fn generate_order(
    uid: i64,
    inst_id: i64,
    level: i64,
    strategy: &str,
    traits: TradeOrderTraits,
    constants: &TradingConstants,
    max_point: &mut i64,
    fixed: bool,
) -> Option<Value> {
    if strategy == "O_DIAMOND" {
        let delivery = 2_i64;
        let shards = delivery.checked_mul(constants.diamond_rate?)?;
        if fixed {
            *max_point = DIAMOND_ORDER_SECONDS;
        }
        return Some(json!({
            "instId": inst_id,
            "delivery": [{ "id": "3141", "type": "MATERIAL", "count": delivery }],
            "type": "O_DIAMOND",
            "gain": { "id": "4003", "type": "DIAMOND_SHD", "count": shards },
            "buff": [],
        }));
    }
    if traits.special == Some(SpecialOrder::Pepe) {
        if fixed {
            *max_point = PEPE_ORDER_SECONDS;
        }
        return Some(json!({
            "instId": inst_id,
            "delivery": [],
            "type": "O_GOLD",
            "gain": { "id": "4001", "type": "GOLD", "count": if fixed { PEPE_FIXED_GAIN } else { constants.gold_rate * 2 } },
            "buff": [],
            "special": "pepe",
        }));
    }
    if traits.special == Some(SpecialOrder::Closure) {
        if fixed {
            *max_point = order_seconds(2);
        }
        return Some(json!({
            "instId": inst_id,
            "delivery": [{ "id": "3003", "type": "MATERIAL", "count": 2 }],
            "type": "O_GOLD",
            "gain": { "id": "4001", "type": "GOLD", "count": if fixed { CLOSURE_FIXED_GAIN } else { constants.gold_rate * 3 } },
            "buff": [],
            "special": "closure",
        }));
    }
    let rarity = if fixed && traits.use_order_rarity {
        constants.order_rarity(level)
    } else {
        level.clamp(1, 3)
    };
    let mut count = pick_count(
        rarity,
        traits.warmup_alpha,
        traits.warmup_beta,
        roll(uid, inst_id),
    );
    // 尤里卡和违约索赔修改交付与报酬，获取时长继承原订单。
    *max_point = order_seconds(count);
    let forced = fixed && traits.force_two;
    let mut special = None;
    if forced {
        count = 2;
    } else if traits.law && count < 4 {
        special = Some("breach");
        count = count.saturating_add(traits.against_extra.max(0));
    }
    let gain_bonus = if !forced && special.is_none() && count > 3 {
        traits.long_bonus.max(0)
    } else {
        0
    };
    let mut order = json!({
        "instId": inst_id,
        "delivery": [{ "id": "3003", "type": "MATERIAL", "count": count }],
        "type": "O_GOLD",
        "gain": {
            "id": "4001",
            "type": "GOLD",
            "count": count * constants.gold_rate + gain_bonus,
        },
        "buff": [],
    });
    if let Some(special) = special {
        order["special"] = json!(special);
    }
    Some(order)
}
