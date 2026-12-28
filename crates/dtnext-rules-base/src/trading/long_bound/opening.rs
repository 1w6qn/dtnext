use super::{
    fit_future_orders_with_history, opening_orders, pending_path, pick_count, premium_release_times,
    roll, scaled_work, stock_rate_prefix, stored_trading_remaining, BTreeMap, BTreeSet,
    Operator, Package, PlayerState, RoomSlot, TradeOrderTraits, VisitPlan,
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

enum Order {
    Fresh,
    Locked,
    Legacy(i64),
}

pub(super) struct Station {
    pub(super) stored_speed: Option<f64>,
    pub(super) stock: usize,
    remaining: f64,
    partial: bool,
    order: Order,
}

impl Station {
    pub(super) fn read(
        state: &mut PlayerState,
        slot: &str,
        start: i64,
        clock: Option<i64>,
        ids: Option<&mut BTreeSet<i64>>,
    ) -> Option<Self> {
        let room = state.get(&["building", "rooms", "TRADING", slot])?;
        let (stock, id, work) = opening_orders(&room, start, ids)?;
        let remaining = stored_trading_remaining(work.point, work.max);
        let order = match crate::ext::ext_get(state, &pending_path(slot)) {
            Some(order) if order["instId"].as_i64() == Some(id) => Order::Locked,
            Some(_) => return None,
            None if remaining < work.max as f64 => Order::Legacy(id),
            None => Order::Fresh,
        };
        Some(Self {
            stored_speed: room["buff"]["speed"].as_f64(),
            stock,
            remaining,
            partial: clock == Some(start) && work.partial(),
            order,
        })
    }

    pub(super) fn incoming(&self) -> bool {
        !matches!(self.order, Order::Fresh)
    }

    // 非空队列临时装满时可重置到期或未开工的单。边界处已开工的单保留剩余工时。
    pub(super) fn required_work(&self) -> Option<f64> {
        (self.stock == 0 || self.partial).then_some(self.remaining)
    }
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
    stations: Vec<(Vec<i64>, Station)>,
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
        if !(1..=3).contains(level) {
            return None;
        }
        let station = Station::read(
            state, slot, plan.start, Some(plan.opening_clock), Some(&mut self.ids),
        )?;
        self.initial = self.initial.max(station.stock as i64);
        self.staffed |= members.contains(&roster.holder);

        // 已成单和已锁单由调用方按导入收益另计。旧计时没有锁定内容，
        // 结算按非固定分支走站级分布，允许所有可用的暖机档位。
        if let Order::Legacy(pending) = station.order {
            let value = roll(self.uid, pending);
            if (0..=2).any(|alpha| pick_count(*level, alpha, 0, value) > 3)
                || (roster.beta && pick_count(*level, 0, 1, value) > 3)
            {
                self.imported_clocks += 1;
                let modes = super::premium_modes(value);
                self.legacy = Some(LegacyOrder {
                    slot: slot.clone(),
                    stock: station.stock,
                    speed: station.stored_speed,
                    modes,
                    order: pending,
                });
            }
        }
        self.stations.push((members.clone(), station));
        Some(())
    }

    pub(super) fn room_count(&self) -> usize {
        self.stations.len()
    }

    // 首班已锁订单的溢价单列。新长单只能在当前订单完成后开始。
    pub(super) fn opening_times(&self, curve: &[(i64, i64)]) -> Option<Vec<i64>> {
        let mut opening_times = vec![i64::MAX; curve.len()];
        for (_, station) in &self.stations {
            let stock = station.stock;
            let (index, ready) = if station.incoming() {
                let rate = curve.get(stock)?.0;
                let points = scaled_work(station.required_work().unwrap_or_default())?;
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
        if *self.ids.first()? < 0 || self.stations.iter().any(|(_, station)| !station.incoming()) {
            return None;
        }
        let fastest = curve.iter().map(|&(rate, _)| rate).max()?;
        let first: Vec<_> = self
            .stations
            .iter()
            .map(|(_, station)| {
                // 满仓暂停不会抹去剩余的正工时，换单也至少要等一笔最短单。
                let remaining = scaled_work(station.remaining)?;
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
            .map(|(members, station)| {
                let stored = super::stored_rate(station.stored_speed.unwrap_or_default())?;
                Some(stored.max(super::crew_rate(speed, members, speed.base)?))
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
            .map(|(&rate, (_, station))| {
                if !station.partial || !station.remaining.is_finite() {
                    return None;
                }
                let work = scaled_work(station.remaining)?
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
        let retained = super::stored_rate(speed?)?.checked_add(1)?;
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
