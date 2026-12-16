//! 全站共享生产点上界与逐站换方的整数产出上界。
use super::*;
use anyhow::Context as _;
use std::cmp::Reverse;

const SCALE: i64 = 10_000;

#[derive(Clone, Copy, PartialEq)]
struct Batch {
    points: i64,
    output: i64,
}

struct Station {
    id: String,
    gold: bool,
    experience: bool,
}

pub(super) struct Work {
    pub(super) speed: rules::room_speed::ManufactureSpeedCeiling,
    stations: Vec<Station>,
    gold: Batch,
    experience: Batch,
    product_work_suffixes: Vec<Option<Vec<(i64, i64)>>>,
}

pub(super) struct Output {
    pub(super) bars: i64,
    pub(super) exp: i64,
    pub(super) rank: Option<candidates::Rank>,
    pub(super) product_frontier_size: Option<usize>,
    pub(super) station_frontier: bool,
}

/// Cached by suffix: at each factory count, at most the remaining factories
/// can earn EXP work. Dominated pairs stay dominated after any future shift.
fn product_work(
    speed: &rules::room_speed::ManufactureSpeedCeiling,
    shifts: &[Shift],
    rooms: usize,
) -> Vec<Option<Vec<(i64, i64)>>> {
    let mut result = vec![None; shifts.len()];
    let Some(last) = shifts.iter().rposition(|s| s.visit_at_end) else {
        return result;
    };
    let mut pairs = vec![(0_i64, 0_i64)];
    let mut stored = 0;
    for i in (0..=last).rev() {
        let combine = || -> Option<Vec<(i64, i64)>> {
            let seconds = shifts[i].end.checked_sub(shifts[i].start)?;
            if seconds <= 0 || pairs.len().checked_mul(rooms + 1)? > 8192 {
                return None;
            }
            let mut next = Vec::with_capacity(pairs.len() * (rooms + 1));
            for g in 0..=rooms {
                let gold = seconds.checked_mul(*speed.gold_rates.get(g)?)?;
                let exp = seconds.checked_mul(*speed.experience_rates.get(rooms - g)?)?;
                for &(a, b) in &pairs {
                    next.push((a.checked_add(gold)?, b.checked_add(exp)?));
                }
            }
            next.sort_unstable_by_key(|&(g, e)| (Reverse(g), Reverse(e)));
            let mut best = -1;
            next.retain(|&(_, xp)| {
                if best >= xp {
                    false
                } else {
                    best = xp;
                    true
                }
            });
            Some(next)
        };
        let Some(next) = combine() else { break };
        stored += next.len();
        if stored > 32_768 {
            break;
        }
        result[i] = Some(next.clone());
        pairs = next;
    }
    result
}

impl Work {
    // 每班每站只用一种配方。给定作战记录批数，保留最多能同时生产的赤金批数。
    // 总工时界仍会在合并后约束实际批数，因此每站也允许少生产一些记录。
    fn station_frontier(
        &self,
        model: &Model<'_>,
        state: &mut PlayerState,
        shifts: &[Shift],
    ) -> Option<Vec<i64>> {
        let last = shifts.iter().rposition(|s| s.visit_at_end)?;
        if last >= 168 {
            return None;
        }
        let mut frontier = vec![0_i64];
        for station in &self.stations {
            let path = |field| ["building", "rooms", "MANUFACTURE", &station.id, field];
            let start = shifts[0].start;
            if state
                .get_i64(&path("lastUpdateTime"))
                .is_some_and(|t| t < start)
            {
                return None;
            }
            let progress = (state
                .get_f64(&path("processPoint"))
                .unwrap_or_default()
                .max(0.0)
                * SCALE as f64)
                .ceil() as i64;
            let formula = current_formula(state, &station.id);
            let item = formula
                .as_ref()
                .and_then(|id| model.formulas.get(id))
                .map(|f| &f.item_id);
            let old_gold = item.is_some_and(|s| s == GOLD_BAR);
            let old_exp = item.is_some_and(|s| model.exp_items.contains_key(s));
            // dp[i][n] 是前 i 班产出 n 批记录时最多的赤金批数。枚举最后一段
            // 连续生产的起点，同配方连续段可合并，只有开场延续原配方才能带入进度。
            let mut dp = vec![vec![0_i64]];
            for end in 0..=last {
                let mut row = Vec::new();
                for (first, prev) in dp.iter().enumerate() {
                    let elapsed = shifts[end].end - shifts[first].start;
                    let points = elapsed.checked_mul(self.speed.single_rate.checked_add(1)?)?;
                    let count = |keep: bool, batch: Batch| {
                        (points + if first == 0 && keep { progress } else { 0 })
                            / SCALE
                            / batch.points
                    };
                    let gold = if station.gold {
                        count(old_gold, self.gold)
                    } else {
                        0
                    };
                    let n = if station.experience {
                        count(old_exp, self.experience) as usize
                    } else {
                        0
                    };
                    if prev.len() + n > 1025 {
                        return None;
                    }
                    if row.len() < prev.len() + n {
                        row.resize(prev.len() + n, -1);
                    }
                    for (i, &bars) in prev.iter().enumerate() {
                        if bars < 0 {
                            continue;
                        }
                        if station.gold {
                            row[i] = row[i].max(bars + gold);
                        }
                        if station.experience {
                            row[i + n] = row[i + n].max(bars);
                        }
                    }
                }
                dp.push(row);
            }
            let mut local = dp.pop()?;
            if local.iter().all(|&bars| bars < 0) {
                return None;
            }
            for i in (1..local.len()).rev() {
                local[i - 1] = local[i - 1].max(local[i]);
            }
            let mut merged = vec![0; frontier.len() + local.len() - 1];
            for (i, &a) in frontier.iter().enumerate() {
                for (j, &b) in local.iter().enumerate() {
                    merged[i + j] = merged[i + j].max(a + b);
                }
            }
            frontier = merged;
        }
        Some(frontier)
    }

    pub(super) fn new(
        model: &Model<'_>,
        state: &mut PlayerState,
        shifts: &[Shift],
    ) -> Result<Self> {
        let mut stations = Vec::new();
        let mut gold = None;
        let mut experience = None;
        let mut seats = None;
        let mut recipes = BTreeSet::new();
        let mut gold_recipes = BTreeSet::new();
        let mut experience_recipes = BTreeSet::new();
        for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
            if *seats.get_or_insert(room.seats) != room.seats {
                bail!("不同座位数的制造站须分别界定");
            }
            let mut station = Station {
                id: room.id.clone(),
                gold: false,
                experience: false,
            };
            let current = current_formula(state, &room.id).context("未设置现用配方")?;
            for recipe in std::iter::once(&current)
                .chain(&room.production.options)
                .chain(&room.production.mandatory)
            {
                let f = model.formulas.get(recipe).context("内容包缺少启用的配方")?;
                recipes.insert(recipe.clone());
                let (target, value) = if f.item_id == GOLD_BAR {
                    gold_recipes.insert(recipe.clone());
                    station.gold = true;
                    (&mut gold, 1)
                } else if let Some(&exp) = model.exp_items.get(&f.item_id) {
                    experience_recipes.insert(recipe.clone());
                    station.experience = true;
                    (&mut experience, exp)
                } else {
                    continue;
                };
                let batch = Batch {
                    points: f.cost_point,
                    output: f.count.checked_mul(value).context("每批产量超出计算范围")?,
                };
                // 多档配方不能直接按最好的一档整除，余量可能还能生产低档产品。
                ensure!(
                    batch.points > 0 && batch.output > 0 && *target.get_or_insert(batch) == batch,
                    "同类配方包含不同批次规格，工时界不适用"
                );
            }
            stations.push(station);
        }
        let speed = rules::room_speed::manufacture_speed_ceiling(
            model.package,
            state,
            stations.len(),
            seats.context("没有可用制造站")?,
            &recipes,
            &gold_recipes,
            &experience_recipes,
        )
        .map_err(anyhow::Error::msg)?;
        let absent = Batch {
            points: 1,
            output: 0,
        };
        let product_work_suffixes = product_work(&speed, shifts, stations.len());
        Ok(Self {
            speed,
            stations,
            gold: gold.unwrap_or(absent),
            experience: experience.unwrap_or(absent),
            product_work_suffixes,
        })
    }

    // t 是所有站用于非赤金配方的总秒数。以各班时长的最大公约数为单位，
    // 枚举一班里有几站生产赤金。表中保留至少占用 t 时还能分给赤金的最大工时。
    fn gold_work(&self, shifts: &[Shift]) -> Option<(i64, Vec<i64>)> {
        let last = shifts.iter().rposition(|s| s.visit_at_end)?;
        let shifts = &shifts[..=last];
        let rooms = self.stations.len();
        let mut unit = 0;
        for s in shifts {
            let mut d = s.end.checked_sub(s.start)?;
            if d <= 0 {
                return None;
            }
            while d != 0 {
                (unit, d) = (d, unit % d);
            }
        }
        let mut dp = vec![0_i64];
        for s in shifts {
            let duration = s.end - s.start;
            let width = usize::try_from(duration / unit).ok()?;
            let size = dp.len().checked_add(rooms.checked_mul(width)?)?;
            if size > 4096 {
                return None;
            }
            let mut next = vec![-1; size];
            for (g, &rate) in self.speed.gold_rates.iter().enumerate() {
                let work = duration.checked_mul(rate)?;
                let lost = (rooms - g) * width;
                for (t, &prior) in dp.iter().enumerate() {
                    if prior >= 0 {
                        next[t + lost] = next[t + lost].max(prior.checked_add(work)?);
                    }
                }
            }
            dp = next;
        }
        for i in (1..dp.len()).rev() {
            dp[i - 1] = dp[i - 1].max(dp[i]);
        }
        Some((unit, dp))
    }

    pub(super) fn output(
        &self,
        model: &Model<'_>,
        state: &mut PlayerState,
        shifts: &[Shift],
        seconds: i64,
        value: impl Fn(i64, i64) -> Option<candidates::Rank>,
    ) -> Option<Output> {
        let start = shifts[0].start;
        let mut shared = self.speed.total_rate.checked_mul(seconds)?;
        let single = self.speed.single_rate.checked_mul(seconds)?;
        let mut bars = 0;
        let mut records = 0;
        let mut gold_credit = 0_i64;
        let mut exp_credit = 0_i64;
        for station in &self.stations {
            let path = |field| ["building", "rooms", "MANUFACTURE", &station.id, field];
            let last = state.get_i64(&path("lastUpdateTime")).unwrap_or(start);
            let lag = start.checked_sub(last)?.max(0);
            let progress = state
                .get_f64(&path("processPoint"))
                .unwrap_or_default()
                .max(0.0);
            let carry = lag
                .checked_mul(self.speed.single_rate)?
                .checked_add((progress * SCALE as f64).ceil() as i64)?;
            // 每次有效结算至少推进一秒。将每秒的浮点吸附误差放宽到万分之一点。
            let credit = carry.checked_add(seconds)?.checked_add(lag)?;
            let overhead = lag
                .checked_mul(self.speed.single_rate)?
                .checked_add(seconds)?
                .checked_add(lag)?;
            let current = current_formula(state, &station.id);
            let item = current
                .as_ref()
                .and_then(|id| model.formulas.get(id))
                .map(|f| &f.item_id);
            gold_credit = gold_credit.checked_add(if item.is_some_and(|id| id != GOLD_BAR) {
                overhead
            } else {
                credit
            })?;
            exp_credit = exp_credit.checked_add(
                if item.is_some_and(|id| !model.exp_items.contains_key(id)) {
                    overhead
                } else {
                    credit
                },
            )?;
            let local = single.checked_add(credit)?;
            if local > 1_000_000_000 * SCALE {
                return None;
            }
            shared = shared.checked_add(credit)?;
            let points = local / SCALE;
            if station.gold {
                bars += points / self.gold.points;
            }
            if station.experience {
                records += points / self.experience.points;
            }
        }
        let points = shared / SCALE;
        let mut bars = bars.min(points / self.gold.points);
        let mut records = records.min(points / self.experience.points);
        let gold_work = self.gold_work(shifts);
        let simultaneous = |n: i64| -> Option<i64> {
            let (unit, available) = gold_work.as_ref()?;
            let need = n
                .checked_mul(self.experience.points)?
                .checked_mul(SCALE)?
                .saturating_sub(exp_credit)
                .max(0);
            let step = unit.checked_mul(self.speed.single_rate)?;
            let occupied = need / step + i64::from(need % step != 0);
            let work = available
                .get(usize::try_from(occupied).ok()?)
                .copied()
                .unwrap_or(0);
            Some(work.checked_add(gold_credit)? / SCALE / self.gold.points)
        };
        bars = bars.min(simultaneous(0).unwrap_or(bars));
        let products = self
            .product_work_suffixes
            .len()
            .checked_sub(shifts.len())
            .and_then(|index| self.product_work_suffixes.get(index))
            .and_then(Option::as_ref);
        let product_bars = |n: i64| -> Option<i64> {
            let pairs = products.as_ref()?;
            let needed = n
                .checked_mul(self.experience.points)?
                .checked_mul(SCALE)?
                .saturating_sub(exp_credit)
                .max(0);
            pairs
                .get(pairs.partition_point(|&(_, xp)| xp < needed))
                .map(|&(gold, _)| gold.saturating_add(gold_credit) / SCALE / self.gold.points)
        };
        if let Some(pairs) = &products {
            let &(_, peak_exp) = pairs.last()?;
            records =
                records.min(peak_exp.checked_add(exp_credit)? / SCALE / self.experience.points);
            bars = bars.min(product_bars(0)?);
        }
        let frontier = self.station_frontier(model, state, shifts);
        if let Some(limits) = &frontier {
            bars = bars.min(limits[0]);
            records = records.min(limits.len() as i64 - 1);
        }
        // 固定经验批数后，剩余生产点全部用于赤金即为该切片的上界。
        if records > 10_000 {
            return None;
        }
        let rank = (0..=records)
            .filter_map(|n| {
                let local = frontier.as_ref().map_or(bars, |limits| limits[n as usize]);
                let local = local.min(simultaneous(n).unwrap_or(local));
                let local = local.min(product_bars(n).unwrap_or(local));
                let gold = local.min((points - n * self.experience.points) / self.gold.points);
                value(gold * self.gold.output, n * self.experience.output)
            })
            .max();
        Some(Output {
            bars: bars * self.gold.output,
            exp: records * self.experience.output,
            rank,
            product_frontier_size: products.map(Vec::len),
            station_frontier: frontier.is_some(),
        })
    }
}
