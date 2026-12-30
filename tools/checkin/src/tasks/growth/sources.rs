use super::*;
use chrono::{DateTime, Datelike};
use serde::Serialize;
use std::collections::BTreeSet;

fn replay(ctx: &Context, id: &str) -> bool {
    let logged = ctx.config["battleLog"][id].is_object();
    if !logged && ctx.config["battlePlan"]["deriveBattleData"] == false {
        return false;
    }
    match ctx.data["dungeon"]["stages"][id].get("hasBattleReplay") {
        Some(flag) => flag == 1,
        None => logged,
    }
}

struct Calendar {
    windows: &'static Value,
    stages: &'static Value,
    now: i64,
    weekday: i64,
}

impl Calendar {
    fn new(now: i64) -> Result<Self> {
        let local = DateTime::from_timestamp(now + 8 * 3600, 0).context("无效的业务时间")?;
        Ok(Self {
            windows: table("stage-availability")?,
            stages: table("stages")?,
            now,
            weekday: i64::from(local.weekday().number_from_monday()),
        })
    }

    fn open(&self, id: &str, respect_days: bool) -> bool {
        let availability = &self.windows["stages"][id];
        match self.stages[id][3].as_str() {
            Some("DAILY") if respect_days => {
                let days = list(&availability["daysOfWeek"]);
                days.is_empty() || days.iter().any(|day| day == self.weekday)
            }
            Some("ACTIVITY") => {
                let Some(activity) = availability["activityId"].as_str() else {
                    return false;
                };
                let window = &self.windows["activities"][activity];
                window["startTime"]
                    .as_i64()
                    .zip(window["endTime"].as_i64())
                    .is_some_and(|(start, end)| (start..=end).contains(&self.now))
            }
            Some(_) => true,
            None => false,
        }
    }
}

pub(crate) fn available(ctx: &Context, stage: &str) -> Result<bool> {
    Ok(replay(ctx, stage) && Calendar::new(ctx.now())?.open(stage, true))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Source {
    stage_id: &'static str,
    stage_label: String,
    stage_type: &'static str,
    ap_cost: i64,
    occ_per: &'static str,
    expected_rate: f64,
    rate_source: &'static str,
    pub expected_ap_per_item: f64,
}

#[derive(Default)]
pub(super) struct Sources {
    pub open: Vec<Source>,
    daily: bool,
    activity: bool,
    no_replay: bool,
    days: BTreeSet<i64>,
}

impl Sources {
    pub fn unavailable(&self) -> String {
        if self.no_replay {
            return "当前没有可用的代理记录".into();
        }
        if self.daily {
            if self.days.is_empty() {
                return "未将资源本纳入选关".into();
            }
            let days = self
                .days
                .iter()
                .map(|day| {
                    let label = ["一", "二", "三", "四", "五", "六", "日"][*day as usize - 1];
                    format!("周{label}")
                })
                .collect::<Vec<_>>()
                .join("、");
            return format!("资源本今日未开放，开放日为{days}");
        }
        if self.activity {
            return "当前没有可用的活动关卡".into();
        }
        "没有可刷关卡".into()
    }
}

pub(super) struct Drops {
    pub index: BTreeMap<&'static str, Sources>,
    pub weekday: i64,
}

fn estimate(occurrence: &str) -> f64 {
    match occurrence {
        "ALWAYS" => 1.0,
        "ALMOST" => 0.55,
        "OFTEN" => 0.4,
        "USUAL" => 0.25,
        _ => 0.1,
    }
}

impl Drops {
    pub fn load(ctx: &Context, catalog: &Catalog) -> Result<Self> {
        let calendar = Calendar::new(ctx.now())?;
        let options = &ctx.config["battlePlan"]["growth"];
        let rates = &table("drop-rates")?["stages"];
        let mut raw = BTreeMap::<&str, Vec<(&str, &str)>>::new();
        for (stage, drops) in entries(table("stage-drops")?) {
            for (item, occ) in entries(drops) {
                if let Some(occ) = occ.as_str() {
                    raw.entry(item).or_default().push((stage, occ));
                }
            }
        }
        for (id, item) in entries(catalog.items) {
            if raw.contains_key(id) {
                continue;
            }
            for drop in list(&item["stageDropList"]) {
                if let Some(pair) = drop["stageId"].as_str().zip(drop["occPer"].as_str()) {
                    raw.entry(id).or_default().push(pair);
                }
            }
        }
        let mut index = BTreeMap::new();
        for (item, candidates) in raw {
            let mut sources = Sources::default();
            for (id, occurrence) in candidates {
                let stage = &calendar.stages[id];
                let Some(kind) = stage[3].as_str() else {
                    continue;
                };
                let ap = num(&stage[2]);
                if ap <= 0 {
                    continue;
                }
                match kind {
                    "MAIN" | "SUB" => (),
                    "DAILY" => {
                        sources.daily = true;
                        if options["includeDailyStages"] != true && item != CERTIFICATE {
                            continue;
                        }
                    }
                    "ACTIVITY" => {
                        sources.activity = true;
                        if options["includeActivities"] == false {
                            continue;
                        }
                    }
                    _ => continue,
                }
                if !calendar.open(id, options["respectOpenDays"] != false) {
                    let days = &calendar.windows["stages"][id]["daysOfWeek"];
                    sources.days.extend(
                        list(days)
                            .iter()
                            .map(num)
                            .filter(|day| (1..=7).contains(day)),
                    );
                    continue;
                }
                if !replay(ctx, id) {
                    sources.no_replay = true;
                    continue;
                }
                let sample = rates[id][item]["rate"].as_f64().filter(|n| *n > 0.0);
                let rate = sample.unwrap_or_else(|| estimate(occurrence));
                let code = stage[0].as_str().unwrap_or(id);
                let name = stage[1].as_str().unwrap_or_default();
                sources.open.push(Source {
                    stage_id: id,
                    stage_label: format!("{code} {name}").trim().into(),
                    stage_type: kind,
                    ap_cost: ap,
                    occ_per: occurrence,
                    expected_rate: rate,
                    rate_source: if sample.is_some() {
                        "penguin-stats"
                    } else {
                        "occPer-estimate"
                    },
                    expected_ap_per_item: ap as f64 / rate,
                });
            }
            sources.open.sort_by(|a, b| {
                a.expected_ap_per_item
                    .total_cmp(&b.expected_ap_per_item)
                    .then(a.stage_id.cmp(b.stage_id))
            });
            index.insert(item, sources);
        }
        Ok(Self {
            index,
            weekday: calendar.weekday,
        })
    }

    pub fn sources(&self, item: &str) -> &[Source] {
        self.index
            .get(item)
            .map(|s| s.open.as_slice())
            .unwrap_or_default()
    }

    pub fn acquisition(
        &self,
        catalog: &Catalog,
        needs: &Items,
        limit: usize,
        details: &mut Vec<String>,
    ) -> Acquisition {
        let mut plan = Acquisition::default();
        let mut remaining: BTreeMap<_, _> = needs
            .iter()
            .map(|(id, &count)| (id.as_str(), count as f64))
            .collect();
        for _ in 0..200 {
            let mut groups = BTreeMap::<&str, (&Source, i64, usize)>::new();
            for (&item, &missing) in &remaining {
                if missing <= 0.0001 {
                    continue;
                }
                let Some(best) = self.sources(item).first() else {
                    continue;
                };
                let group = groups.entry(best.stage_id).or_insert((best, 1, 0));
                let runs = (missing / best.expected_rate.max(0.01)).ceil() as i64;
                group.1 = group.1.max(runs.min(9999));
                group.2 += 1;
            }
            let Some((source, runs, _)) = groups.into_values().min_by_key(|(stage, n, items)| {
                (n * stage.ap_cost, std::cmp::Reverse(*items), stage.stage_id)
            }) else {
                break;
            };
            if plan.stages.len() >= limit {
                details.push(format!("达到选关上限 {limit}，部分缺口留待后续规划"));
                break;
            }
            let id = source.stage_id;
            let mut covers = Vec::new();
            let mut estimated = false;
            for (&item, missing) in &mut remaining {
                if *missing <= 0.0001 {
                    continue;
                }
                let Some(drop) = self.sources(item).iter().find(|s| s.stage_id == id) else {
                    continue;
                };
                estimated |= drop.rate_source == "occPer-estimate";
                let amount = drop.expected_rate * runs as f64;
                *missing = (*missing - amount).max(0.0);
                covers.push(json!({"itemId": item, "name": catalog.name(item), "expected": (amount * 100.0).round() / 100.0}));
            }
            let ap = runs * source.ap_cost;
            plan.ap += ap;
            plan.battles += runs;
            if let Some(index) = plan.stages.iter().position(|stage| *stage == id) {
                let step = &mut plan.steps[index];
                step["times"] = json!(num(&step["times"]) + runs);
                step["estimatedAp"] = json!(num(&step["estimatedAp"]) + ap);
                if let Some(old) = step["covers"].as_array_mut() {
                    for cover in covers {
                        if let Some(entry) = old.iter_mut().find(|c| c["itemId"] == cover["itemId"])
                        {
                            let sum = entry["expected"].as_f64().unwrap_or_default()
                                + cover["expected"].as_f64().unwrap_or_default();
                            entry["expected"] = json!((sum * 100.0).round() / 100.0);
                        } else {
                            old.push(cover)
                        }
                    }
                }
            } else {
                plan.stages.push(id);
                plan.steps.push(json!({
                    "stageId": id, "stageLabel": source.stage_label, "stageType": source.stage_type,
                    "daily": source.stage_type == "DAILY", "times": runs, "apCost": source.ap_cost,
                    "estimatedAp": ap, "covers": covers,
                    "rateSource": if estimated { "occPer-estimate" } else { "penguin-stats" },
                }));
            }
        }
        for step in &plan.steps {
            let label = step["stageLabel"].as_str().unwrap_or_default();
            let source = if step["rateSource"] == "penguin-stats" {
                "企鹅物流统计"
            } else {
                "含掉落档次估算"
            };
            let targets = list(&step["covers"])
                .iter()
                .map(|c| {
                    format!(
                        "{}约 {} 件",
                        c["name"].as_str().unwrap_or_default(),
                        c["expected"]
                    )
                })
                .collect::<Vec<_>>()
                .join("、");
            details.push(format!(
                "{label} 约 {} 场，{} 理智，{targets}（{source}）",
                step["times"], step["estimatedAp"]
            ));
        }
        plan
    }
}

#[derive(Default)]
pub(super) struct Acquisition {
    pub stages: Vec<&'static str>,
    pub steps: Vec<Value>,
    pub battles: i64,
    pub ap: i64,
}
