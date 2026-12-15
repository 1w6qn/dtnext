//! 用生产点给剩余班次定界。允许转移进度和任意时刻换方，但同一生产点只能花一次。
use super::*;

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
}

pub(super) struct Output {
    pub(super) bars: i64,
    pub(super) exp: i64,
    pub(super) objective: i128,
}

impl Work {
    pub(super) fn new(model: &Model<'_>, state: &mut PlayerState) -> Option<Self> {
        let mut stations = Vec::new();
        let mut gold = None;
        let mut experience = None;
        let mut seats = None;
        let mut recipes = BTreeSet::new();
        for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
            if *seats.get_or_insert(room.seats) != room.seats {
                return None;
            }
            let mut station = Station {
                id: room.id.clone(),
                gold: false,
                experience: false,
            };
            let current = current_formula(state, &room.id)?;
            for recipe in std::iter::once(&current)
                .chain(&room.production.options)
                .chain(&room.production.mandatory)
            {
                let f = model.formulas.get(recipe)?;
                recipes.insert(recipe.clone());
                let (target, value) = if f.item_id == GOLD_BAR {
                    station.gold = true;
                    (&mut gold, 1)
                } else if let Some(&exp) = model.exp_items.get(&f.item_id) {
                    station.experience = true;
                    (&mut experience, exp)
                } else {
                    continue;
                };
                let batch = Batch {
                    points: f.cost_point,
                    output: f.count.checked_mul(value)?,
                };
                // 多档配方不能直接按最好的一档整除，余量可能还能生产低档产品。
                if batch.points <= 0 || batch.output <= 0 || *target.get_or_insert(batch) != batch {
                    return None;
                }
            }
            stations.push(station);
        }
        let speed = rules::room_speed::manufacture_speed_ceiling(
            model.package,
            state,
            stations.len(),
            seats?,
            &recipes,
        )?;
        let absent = Batch {
            points: 1,
            output: 0,
        };
        Some(Self {
            speed,
            stations,
            gold: gold.unwrap_or(absent),
            experience: experience.unwrap_or(absent),
        })
    }

    pub(super) fn output(
        &self,
        state: &mut PlayerState,
        start: i64,
        seconds: i64,
        value: impl Fn(i64, i64) -> i128,
    ) -> Option<Output> {
        let mut shared = self.speed.total_rate.checked_mul(seconds)?;
        let single = self.speed.single_rate.checked_mul(seconds)?;
        let mut bars = 0;
        let mut records = 0;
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
        let bars = bars.min(points / self.gold.points);
        let records = records.min(points / self.experience.points);
        // 固定经验批数后，剩余生产点全部用于赤金即为该切片的上界。
        if records > 10_000 {
            return None;
        }
        let objective = (0..=records)
            .map(|n| {
                let gold = bars.min((points - n * self.experience.points) / self.gold.points);
                value(gold * self.gold.output, n * self.experience.output)
            })
            .max()?;
        Some(Output {
            bars: bars * self.gold.output,
            exp: records * self.experience.output,
            objective,
        })
    }
}
