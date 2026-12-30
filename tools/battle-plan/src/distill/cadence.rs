use super::{ordering::Slot, timing::Distribution};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const NAMES: [&str; 8] = [
    "nominal",
    "nominal_per_group",
    "nominal_per_spawn",
    "countdown",
    "countdown_per_group",
    "countdown_per_spawn",
    "events",
    "reservation",
];

#[derive(Default, Serialize)]
struct Score {
    absolute: Distribution,
    relative_to_first: Distribution,
    absolute_relative_error: Distribution,
    drift_at_last: Distribution,
    mean_absolute_error_by_battle: Vec<f64>,
}

impl Score {
    fn loss(&self) -> Option<f64> {
        let v = &self.mean_absolute_error_by_battle;
        (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
    }
}

#[derive(Default, Serialize)]
pub(super) struct Cadence {
    sampled_battles: usize,
    reordered_battles: usize,
    skipped: BTreeMap<&'static str, usize>,
    #[serde(skip)]
    assets: BTreeSet<String>,
    #[serde(skip)]
    by_asset: BTreeMap<String, BTreeMap<&'static str, Vec<f64>>>,
    hypotheses: BTreeMap<&'static str, Score>,
    simultaneous_observation_spread: Distribution,
}

impl Cadence {
    pub fn add(
        &mut self,
        asset: &str,
        random: bool,
        aligned: Option<&[Slot]>,
        callbacks: &[Option<u32>],
    ) -> Option<Value> {
        let mut skip = |reason: &'static str| {
            *self.skipped.entry(reason).or_default() += 1;
            None
        };
        if random {
            return skip("random_schedule");
        }
        let Some(plan) = aligned else {
            return skip("not_aligned");
        };
        let n = plan
            .iter()
            .take(callbacks.len())
            .take_while(|p| p.wave == 0)
            .count();
        if n < 2 {
            return skip("short_initial_wave");
        }
        let slots = &plan[..n];
        let Some(seen) = callbacks[..n].iter().copied().collect::<Option<Vec<_>>>() else {
            return skip("missing_observation");
        };
        let mut countdown: Vec<_> = plan
            .iter()
            .take_while(|p| p.wave == 0)
            .map(|p| p.countdown_tick)
            .collect();
        countdown.sort_unstable();
        let wave = || plan.iter().take_while(|p| p.wave == 0);
        let mut events: Vec<_> = wave().map(|p| p.event_tick).collect();
        let mut reservations: Vec<_> = wave().map(|p| p.reservation_tick).collect();
        events.sort_unstable();
        reservations.sort_unstable();
        if slots
            .iter()
            .zip(&countdown)
            .any(|(p, k)| p.countdown_tick != *k)
        {
            self.reordered_battles += 1;
        }
        if seen.windows(2).any(|p| p[0] > p[1]) {
            return skip("callback_clock_reversed");
        }
        self.sampled_battles += 1;
        self.assets.insert(asset.into());
        let mut spans = Vec::new();
        let mut first = 0;
        let mut group = 0;
        let mut countdown_group = 0;
        let mut calculated = Vec::with_capacity(n);
        for (i, p) in slots.iter().enumerate() {
            if i > 0 && p.wave_tick != slots[i - 1].wave_tick {
                group += 1;
            }
            let t = i64::from(p.wave_tick);
            if i > 0 && countdown[i] != countdown[i - 1] {
                countdown_group += 1;
            }
            let k = i64::from(countdown[i]);
            calculated.push([
                t,
                t + group,
                t + i as i64,
                k,
                k + countdown_group,
                k + i as i64,
                i64::from(events[i]),
                i64::from(reservations[i]),
            ]);
            if i + 1 == n || p.wave_tick != slots[i + 1].wave_tick {
                if i > first
                    && plan
                        .get(i + 1)
                        .is_none_or(|next| next.wave != 0 || next.wave_tick != p.wave_tick)
                {
                    self.simultaneous_observation_spread
                        .0
                        .push(i64::from(seen[i]) - i64::from(seen[first]));
                }
                first = i + 1;
            }
            spans.push(json!([
                p.wave_tick,
                countdown[i],
                seen[i],
                p.fragment,
                events[i],
                reservations[i]
            ]));
        }
        let mut errors = BTreeMap::new();
        let mut losses = BTreeMap::new();
        for (j, &name) in NAMES.iter().enumerate() {
            let stat = self.hypotheses.entry(name).or_default();
            let offset = i64::from(seen[0]) - calculated[0][j];
            let mut sum = 0u64;
            for (i, &t) in seen.iter().enumerate() {
                let error = i64::from(t) - calculated[i][j];
                stat.absolute.0.push(error);
                if i == 0 {
                    continue;
                }
                let relative = error - offset;
                sum += relative.unsigned_abs();
                stat.relative_to_first.0.push(relative);
                stat.absolute_relative_error.0.push(relative.abs());
                if i + 1 == n {
                    stat.drift_at_last.0.push(relative);
                    errors.insert(name, relative);
                }
            }
            let loss = sum as f64 / (n - 1) as f64;
            stat.mean_absolute_error_by_battle.push(loss);
            self.by_asset
                .entry(asset.to_owned())
                .or_default()
                .entry(name)
                .or_default()
                .push(loss);
            losses.insert(name, loss);
        }
        Some(json!({"initial_wave":spans,"last_drift":errors,"mean_absolute_error":losses}))
    }
}

pub(super) fn select(training: &Cadence, holdout: &Cadence) -> Value {
    let selected = NAMES
        .iter()
        .copied()
        .filter_map(|k| Some((k, training.hypotheses.get(k)?.loss()?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(name, _)| name);
    let unseen: Vec<_> = holdout.assets.difference(&training.assets).collect();
    let scores=NAMES.map(|name|{
        let unknown=unseen.iter().filter_map(|asset|holdout.by_asset.get(*asset)?.get(name))
            .flatten().copied().collect::<Vec<_>>();
        json!({"name":name,"training":training.hypotheses.get(name).and_then(Score::loss),
            "holdout":holdout.hypotheses.get(name).and_then(Score::loss),
            "new_level_battles":unknown.len(),"new_level_holdout":(!unknown.is_empty()).then(||unknown.iter().sum::<f64>()/unknown.len() as f64)})
    });
    json!({"selected_on_training":selected,"relative_mean_absolute_error_frames":scores,
        "unseen_holdout_levels":unseen,"official_match":null,
        "rows":["nominal_tick","countdown_tick","observed_tick","fragment","events_tick","reservation_tick"],
        "scope":"仅首波、非随机、出场序列可按计划帧分组对齐的观测前缀。名义帧按每个延时乘30取整，倒计时按录像量化步长逐个延时向上取整。另分别假设每个先前计划帧组或每个先前出场占用一帧。events 计入片段、出场、剧情与路线预览等队列节点。reservation 在此基础上按预制体中可解析的提前量估计出生预约回调，仅用于比较。各时钟分别按首波预计时间排序，只按回调序号比较，不绑定敌人实例。fragment 按名义时刻列出。每场相对首个回调求绝对误差均值，各场等权，按训练组排序，同时报告历史留出组和新地图。探索过的样本不可用于正式验收。回调延迟会影响排序，不能作为实测逻辑时钟。"})
}
