use super::{
    committed_opening_work, fit_future_orders_with_history, pending_path, pick_count,
    premium_release_times, roll, stock_rate_prefix, stored_trading_remaining, BTreeMap, BTreeSet,
    Operator, Package, PlayerState, RoomSlot, TradeOrderTraits, VisitPlan, SCALE,
};
use crate::room_speed::TradeRates;

pub(super) struct Roster {
    pub(super) holder: i64,
    pub(super) traits: BTreeMap<i64, TradeOrderTraits>,
    pub(super) warmup_roles: BTreeMap<i64, u8>,
    beta: bool,
}

impl Roster {
    pub(super) fn read(package: &Package, state: &mut PlayerState) -> Option<Self> {
        let mut holder = None;
        let mut beta = false;
        let mut traits = BTreeMap::new();
        let mut warmup_roles = BTreeMap::new();
        for key in state.object_keys(&["troop", "chars"])? {
            let operator = Operator::read(state, &key)?;
            let mut possible = TradeOrderTraits::default();
            let mut roles = 0_u8;
            for buff in operator.buffs(package, "TRADING", false, true) {
                possible.apply_gain_buff(&buff);
                possible.law |= buff.buff_id.starts_with("trade_ord_law");
                let b = buff.buff_id.as_str();
                if b.starts_with("trade_ord_pepe") || b.starts_with("trade_ord_closure") {
                    return None;
                }
                if b.starts_with("trade_ord_long")
                    && holder.replace(key.parse::<i64>().ok()?).is_some()
                {
                    return None;
                }
                if b.starts_with("trade_ord_wt&cost") {
                    if b.contains("[00") {
                        roles |= 1;
                    }
                    if b.contains("[01") {
                        roles |= 2;
                        beta = true;
                    }
                }
            }
            let inst = key.parse::<i64>().ok()?;
            traits.insert(inst, possible);
            warmup_roles.insert(inst, roles);
        }
        Some(Self {
            holder: holder?,
            traits,
            warmup_roles,
            beta,
        })
    }
}

struct Station {
    members: Vec<i64>,
    stored_speed: f64,
    stock: usize,
    remaining: f64,
    partial: bool,
    incoming: bool,
    required_work: f64,
}

struct LegacyOrder {
    slot: String,
    stock: usize,
    speed: Option<f64>,
    modes: u8,
    order: i64,
}

pub(super) struct Opening {
    pub(super) uid: i64,
    pub(super) initial: i64,
    pub(super) imported_clocks: i64,
    pub(super) staffed: bool,
    pub(super) ids: BTreeSet<i64>,
    stations: Vec<Station>,
    legacy: Option<LegacyOrder>,
}

impl Opening {
    pub(super) fn read(
        state: &mut PlayerState,
        uid: i64,
        slots: &[RoomSlot],
        roster: &Roster,
        plan: &VisitPlan<'_>,
    ) -> Option<Self> {
        let mut opening = Self {
            uid,
            initial: 0,
            imported_clocks: 0,
            staffed: false,
            ids: BTreeSet::new(),
            stations: Vec::new(),
            legacy: None,
        };
        let trade: Vec<_> = slots
            .iter()
            .filter(|slot| slot.room_type == "TRADING")
            .collect();
        if trade.len() != state.object_len(&["building", "rooms", "TRADING"])? {
            return None;
        }
        for station in &trade {
            opening.read_station(state, station, roster, plan)?;
        }
        // 每班每站至多装满一次，交付后才可继续生产。排除订单号饱和及旧号冲突。
        let room_count = i64::try_from(trade.len()).ok()?;
        let growth = plan
            .limit
            .checked_mul(room_count)?
            .checked_mul(plan.durations.len() as i64)?;
        opening
            .ids
            .last()?
            .checked_add(growth)?
            .checked_add(room_count)?;
        Some(opening)
    }

    fn read_station(
        &mut self,
        state: &mut PlayerState,
        station: &RoomSlot,
        roster: &Roster,
        plan: &VisitPlan<'_>,
    ) -> Option<()> {
        let RoomSlot {
            slot_id: slot,
            level,
            members,
            ..
        } = station;
        let start = plan.start;
        let opening_clock = plan.opening_clock;
        let room = state.get(&["building", "rooms", "TRADING", slot])?;
        let stock = room["stock"].as_array()?;
        self.initial = self.initial.max(stock.len() as i64);
        self.staffed |= members.contains(&roster.holder);
        if room["strategy"].as_str() != Some("O_GOLD")
            || room["lastUpdateTime"].as_i64()? < start
            || !(1..=3).contains(level)
        {
            return None;
        }
        let pending = room["next"]["order"].as_i64()?;
        let max = room["next"]["maxPoint"].as_i64()?;
        if pending < 0 || max <= 0 || !self.ids.insert(pending) {
            return None;
        }
        for order in stock {
            if !self.ids.insert(order["instId"].as_i64()?) {
                return None;
            }
        }
        let remaining = stored_trading_remaining(room["next"]["processPoint"].as_f64()?, max);
        let order = crate::ext::ext_get(state, &pending_path(slot));
        let members = members.clone();
        let stored_speed = room["buff"]["speed"].as_f64();
        // 非空队列临时装满时可重置到期或未开工的单。边界处已开工的单保留剩余工时。
        let partial = committed_opening_work(
            Some(opening_clock),
            room["lastUpdateTime"].as_i64(),
            start,
            remaining,
            max,
        );
        let must_pay_incoming = stock.is_empty() || partial;
        self.stations.push(Station {
            members,
            stored_speed: stored_speed.unwrap_or_default(),
            stock: stock.len(),
            remaining,
            partial,
            incoming: order.is_some() || remaining < max as f64,
            required_work: if must_pay_incoming { remaining } else { 0.0 },
        });

        // 已成单和已锁单由调用方按导入收益另计。旧计时没有锁定内容，
        // 结算按非固定分支走站级分布，允许所有可用的暖机档位。
        if let Some(order) = order {
            if order["instId"].as_i64() != Some(pending) {
                return None;
            }
        } else if remaining < max as f64 {
            let value = roll(self.uid, pending);
            if (0..=2).any(|alpha| pick_count(*level, alpha, 0, value) > 3)
                || (roster.beta && pick_count(*level, 0, 1, value) > 3)
            {
                self.imported_clocks += 1;
                let modes = legacy_modes(value);
                self.legacy = Some(LegacyOrder {
                    slot: slot.clone(),
                    stock: stock.len(),
                    speed: stored_speed,
                    modes,
                    order: pending,
                });
            }
        }
        Some(())
    }

    pub(super) fn room_count(&self) -> usize {
        self.stations.len()
    }

    // 首班已锁订单的溢价单列。新长单只能在当前订单完成后开始。
    pub(super) fn opening_times(&self, curve: &[(i64, i64)]) -> Option<Vec<i64>> {
        let mut opening_times = vec![i64::MAX; curve.len()];
        for station in &self.stations {
            let stock = station.stock;
            let (index, ready) = if station.incoming {
                let rate = curve.get(stock)?.0;
                let points = (station.required_work.floor() as i64).checked_mul(SCALE)?;
                ((stock + 1).min(curve.len() - 1), points.checked_div(rate)?)
            } else {
                (stock, 0)
            };
            opening_times[index] = opening_times[index].min(ready);
        }
        Some(opening_times)
    }

    pub(super) fn releases(
        &self,
        curve: &[(i64, i64)],
        shortest: i64,
        seconds: i64,
        warmup_at: Option<(i64, i64)>,
    ) -> Option<Vec<i64>> {
        // 未锁定的首单可沿用已有编号，不能用新发编号的时钟约束它。
        if *self.ids.first()? < 0 || self.stations.iter().any(|station| !station.incoming) {
            return None;
        }
        let fastest = curve.iter().map(|&(rate, _)| rate).max()?;
        let first: Vec<_> = self
            .stations
            .iter()
            .map(|station| {
                // 满仓暂停不会抹去剩余的正工时，换单也至少要等一笔最短单。
                let remaining = (station.remaining.floor() as i64).checked_mul(SCALE)?;
                remaining.min(shortest).checked_div(fastest)
            })
            .collect::<Option<_>>()?;
        let (alpha, beta) = warmup_at?;
        premium_release_times(
            self.uid,
            *self.ids.last()?,
            &first,
            shortest.checked_div(fastest)?,
            seconds,
            alpha,
            beta,
        )
    }

    pub(super) fn histories(&self, plan: &VisitPlan<'_>, speed: &TradeRates) -> Option<Vec<i64>> {
        if plan.opening_clock != plan.start {
            return None;
        }
        self.stations
            .iter()
            .map(|station| {
                let members = &station.members;
                let stored = station.stored_speed;
                if !stored.is_finite() || members.len() > 3 {
                    return None;
                }
                let staffed = members
                    .iter()
                    .copied()
                    .filter(|&id| id > 0)
                    .try_fold(speed.base, |sum, id| {
                        sum.checked_add(*speed.members.get(&id)?)
                    })?;
                Some(staffed.max(((1.0 + stored.max(0.0)) * SCALE as f64).ceil() as i64))
            })
            .collect()
    }

    pub(super) fn boxes(
        &self,
        limit: i64,
        first_histories: Option<&[i64]>,
        shortest: i64,
    ) -> Option<Vec<(i64, i64, usize)>> {
        let limit = usize::try_from(limit).ok()?;
        first_histories?
            .iter()
            .zip(&self.stations)
            .map(|(&rate, station)| {
                if !station.partial || !station.remaining.is_finite() {
                    return None;
                }
                let work = ((station.remaining.floor() as i64).checked_mul(SCALE)?)
                    .min(shortest)
                    .saturating_sub(1)
                    .max(0);
                Some((rate, work, limit.saturating_sub(station.stock)))
            })
            .collect()
    }

    pub(super) fn legacy_terminal(
        &mut self,
        plan: &VisitPlan<'_>,
        curve: &[(i64, i64)],
        shortest: i64,
        long: i64,
    ) -> Option<((String, i64, u8), (i64, i64, i64))> {
        let durations = plan.durations;
        if !plan.anchored() || durations.len() != 2 || self.imported_clocks != 1 || self.staffed {
            return None;
        }
        let LegacyOrder {
            slot,
            stock,
            speed,
            modes,
            order,
        } = self.legacy.take()?;
        let old = speed?;
        if !old.is_finite() {
            return None;
        }
        let retained = (((1.0 + old.max(0.0)) * SCALE as f64).ceil() as i64).checked_add(1)?;
        let mut prefix = stock_rate_prefix(curve)?;
        prefix
            .iter_mut()
            .for_each(|rate| *rate = (*rate).max(retained));
        let cap = fit_future_orders_with_history(&prefix, stock, durations[1], shortest, long)?;
        let terminal_start = plan.start.checked_add(durations[0])?;
        Some((
            (slot, cap, modes),
            (
                order,
                terminal_start,
                terminal_start.checked_add(durations[1])?,
            ),
        ))
    }
}

// 普通档包含所有固定稀有度。暖机档的分布与站级无关。
fn legacy_modes(value: f64) -> u8 {
    u8::from((1..=3).any(|r| pick_count(r, 0, 0, value) > 3))
        | (u8::from(pick_count(3, 1, 0, value) > 3) << 1)
        | (u8::from(pick_count(3, 2, 0, value) > 3) << 2)
        | (u8::from(pick_count(3, 0, 1, value) > 3) << 3)
}
