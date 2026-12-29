//! 全站共享生产点上界与逐站换方的整数产出上界。

mod factory;
mod output;
mod recipes;

pub(super) use factory::{filter_factory_pairs, ObservedFactoryCaps};
use recipes::product_work;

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

struct StationOpening<'a> {
    station: &'a Station,
    lag: i64,
    progress: i64,
    gold: bool,
    experience: bool,
}

pub(super) struct Work {
    pub(super) speed: rules::room::speed::ManufactureSpeedCeiling,
    stations: Vec<Station>,
    gold: Batch,
    experience: Batch,
    product_work_suffixes: Vec<Option<Vec<(i64, i64)>>>,
    observed_recipe_types: BTreeMap<String, bool>,
    ranked_opening_members: Vec<(i64, i64)>,
}

#[derive(Clone, Copy)]
pub(super) enum PairLane {
    Work,
    Recipe(usize),
}

pub(super) struct Output {
    pub(super) bars: i64,
    pub(super) exp: i64,
    pub(super) rank: Option<candidates::Rank>,
    pub(super) product_frontier_size: Option<usize>,
    pub(super) station_frontier: bool,
    pub(super) recipe_cases: Option<RecipeCases>,
}

#[derive(Clone, Copy)]
pub(super) struct OpeningConstraint<'a> {
    pub(super) actions: &'a [Action],
    pub(super) exact_recipes: bool,
    pub(super) fixed_traders: bool,
    pub(super) fixed_factory_prefix: Option<&'a [String]>,
}

#[derive(Clone, Copy)]
pub(super) struct ProductionTarget {
    pub(super) gold: i64,
    pub(super) experience: i64,
}

#[derive(Clone)]
pub(super) struct RecipeCases {
    pub(super) mixed_staff_tightened_patterns: usize,
    pub(super) opening_staff_floor_cuts: usize,
    pub(super) replayed_recipe_history_masks: usize,
    pub(super) patterns: usize,
    pub(super) ranks: Vec<Option<candidates::Rank>>,
    pub(super) final_by_opening: Option<Vec<Vec<Option<candidates::Rank>>>>,
    pub(super) minimum_opening_rates: Option<Vec<Option<Vec<i64>>>>,
    pub(super) minimum_first_rates_by_pair: Option<Vec<Vec<Option<Vec<i64>>>>>,
    pub(super) minimum_final_rates: Option<Vec<Vec<Option<Vec<i64>>>>>,
    pub(super) improvement_pairs: Option<Vec<Vec<Option<ImprovementPair>>>>,
}

#[derive(Clone)]
pub(super) struct ImprovementPair {
    // Room i: first product, fixed imported/same-product second work, divisor.
    first: Vec<(usize, i64, i64)>,
    max_rate: Vec<i64>,
    first_seconds: i64,
    separate_final: [i64; 2],
    // Only achievable relaxation points that can strictly improve.
    // Requirement coordinates are counts of each product's integer batches.
    requirements: Vec<[i64; 2]>,
}

impl ImprovementPair {
    pub(super) fn fits(&self, caps: &[Option<i64>]) -> bool {
        if caps.len() != self.first.len() { return true; }
        let mut products = self.separate_final;
        for (i, &(kind, credit, denom)) in self.first.iter().enumerate() {
            let rate = caps[i].map_or(self.max_rate[i], |r| r.min(self.max_rate[i]));
            let work = i128::from(rate) * i128::from(self.first_seconds) + i128::from(credit);
            let batches = work / i128::from(SCALE) / i128::from(denom);
            let Some(total) = i64::try_from(batches).ok().and_then(|n| products[kind].checked_add(n)) else { return true; };
            products[kind] = total;
        }
        self.requirements.iter().any(|[g, x]| products[0] >= *g && products[1] >= *x)
    }
}

impl Work {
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
        let speed = rules::room::speed::manufacture_speed_ceiling(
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
        let mut ranked_opening_members = speed.opening_member_rates.iter()
            .filter_map(|(&id, &gain)| gain.map(|gain| (gain, id))).collect::<Vec<_>>();
        ranked_opening_members.sort_unstable_by_key(|row| Reverse(*row));
        Ok(Self {
            speed,
            stations,
            gold: gold.unwrap_or(absent),
            experience: experience.unwrap_or(absent),
            product_work_suffixes,
            ranked_opening_members,
            observed_recipe_types: gold_recipes.into_iter().map(|id| (id, true))
                .chain(experience_recipes.into_iter().map(|id| (id, false))).collect(),
        })
    }

    /// Work::new admits this lane only when every actual opening and
    /// allowed Experience recipe has this same positive batch output.
    pub(super) fn experience_batch_quantum(&self) -> Option<i64> {
        (self.experience.output > 0).then_some(self.experience.output)
    }
}
