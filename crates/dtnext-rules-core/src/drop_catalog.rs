use crate::{prelude::*, stage::StandardBattleStage};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    schema_version: u32,
    region: String,
    releases: Vec<(String, String)>,
    minimum_samples: u64,
    windows: Vec<WindowData>,
    fixed: Vec<Fixed>,
    #[serde(default)]
    event_tokens: BTreeMap<String, BTreeMap<String, BTreeMap<String, [Option<i64>; 2]>>>,
    mode_pools: BTreeMap<String, BTreeMap<String, Vec<(u64, Option<String>, i64)>>>,
    bundles: BTreeMap<String, BTreeMap<String, Vec<(u64, Vec<(String, i64)>)>>>,
    unweighted: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixed {
    edition: String,
    stage: String,
    rank: i64,
    first: bool,
    item: String,
    count: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowData {
    stage: String,
    zone: String,
    start: i64,
    end: Option<i64>,
    samples: u64,
    items: Vec<String>,
    // [number of runs, item index, units, ...]. [n] is an observed empty combination.
    outcomes: Vec<Vec<u64>>,
}

pub struct Window {
    pub zone: String,
    pub start: i64,
    pub end: Option<i64>,
    pub samples: u64,
    pub items: Vec<String>,
    pub outcomes: Vec<(u64, Vec<(usize, i64)>)>,
}

pub struct DropPatterns {
    releases: BTreeSet<(String, String)>,
    minimum: u64,
    stages: BTreeMap<String, Vec<Window>>,
    fixed: BTreeMap<(String, String, i64, bool, String), (i64, bool)>,
    modes: BTreeMap<String, BTreeMap<String, Vec<(u64, Option<String>, i64)>>>,
    bundles: BTreeMap<String, BTreeMap<String, Vec<(u64, Vec<(String, i64)>)>>>,
    unweighted: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Debug, Clone, Default)]
pub struct DropCoverage {
    pub sampled: u64,
    pub unconfigured: u64,
    pub unavailable: u64,
    pub uncovered: u64,
    pub incompatible: u64,
}

fn ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 160
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'#' | b'.'))
}

impl DropPatterns {
    pub fn from_json(bytes: &[u8]) -> RuleResult<Self> {
        let data: Document = dtnext_json::from_slice(bytes)
            .map_err(|e| RuleError::internal(format!("data/drop.json: {e}")))?;
        RuleError::internal_if(
            data.schema_version != 1
                || data.region != "CN"
                || data.minimum_samples == 0
                || data.releases.is_empty()
                || data.windows.is_empty(),
            "data/drop.json: 版本、区服、发行或样本不足",
        )?;
        let mut releases = BTreeSet::new();
        for (client, res) in data.releases {
            RuleError::internal_if(
                !ident(&client) || !ident(&res) || !releases.insert((client, res)),
                "data/drop.json: 资源版无效或重复",
            )?;
        }
        let mut stages = BTreeMap::<String, Vec<Window>>::new();
        for row in data.windows {
            RuleError::internal_if(
                !ident(&row.stage)
                    || !ident(&row.zone)
                    || row.start < 0
                    || row.end.is_some_and(|t| t <= row.start)
                    || row.samples == 0
                    || row.outcomes.is_empty()
                    || row.items.len() > 1024
                    || row.items.iter().any(|s| !ident(s))
                    || row.items.iter().collect::<BTreeSet<_>>().len() != row.items.len(),
                "data/drop.json: 关卡、时间、样本或物品索引不合法",
            )?;
            let mut total = 0u64;
            let mut outcomes = Vec::with_capacity(row.outcomes.len());
            let mut seen = BTreeSet::new();
            for compact in row.outcomes {
                RuleError::internal_if(
                    compact.len() % 2 == 0 || compact.len() > 257 || compact[0] == 0,
                    "data/drop.json: 逐局组合格式或频数错误",
                )?;
                let mut items = Vec::with_capacity(compact.len() / 2);
                for pair in compact[1..].chunks_exact(2) {
                    let i = usize::try_from(pair[0])
                        .ok()
                        .filter(|i| *i < row.items.len())
                        .or_internal("掉落物品索引越界")?;
                    let units = i64::try_from(pair[1])
                        .ok()
                        .filter(|n| *n > 0)
                        .or_internal("掉落件数无效")?;
                    items.push((i, units));
                }
                items.sort_unstable_by_key(|(i, _)| *i);
                RuleError::internal_if(
                    items.windows(2).any(|pair| pair[0].0 == pair[1].0)
                        || !seen.insert(items.clone()),
                    "data/drop.json: 重复条目或重复组合",
                )?;
                total = total
                    .checked_add(compact[0])
                    .or_internal("掉落样本总数溢出")?;
                outcomes.push((total, items));
            }
            RuleError::internal_if(
                total != row.samples,
                &format!("data/drop.json: {} 组合次数与总局数不一致", row.stage),
            )?;
            let list = stages.entry(row.stage).or_default();
            RuleError::internal_if(
                list.iter().any(|w| {
                    w.zone == row.zone
                        && row.end.is_none_or(|end| w.start < end)
                        && w.end.is_none_or(|end| row.start < end)
                }),
                "data/drop.json: 同一关卡分区的观测期重叠",
            )?;
            list.push(Window {
                zone: row.zone,
                start: row.start,
                end: row.end,
                samples: row.samples,
                items: row.items,
                outcomes,
            });
        }
        let mut fixed = BTreeMap::new();
        for row in data.fixed {
            RuleError::internal_if(
                !ident(&row.edition)
                    || !ident(&row.stage)
                    || !ident(&row.item)
                    || !matches!(row.rank, 2 | 3)
                    || row.count < 0
                    || fixed
                        .insert(
                            (row.edition, row.stage, row.rank, row.first, row.item),
                            (row.count, false),
                        )
                        .is_some(),
                "data/drop.json: 定额掉落规则无效或重复",
            )?;
        }
        for (edition, items) in data.event_tokens {
            RuleError::internal_if(
                !ident(&edition) || items.is_empty(),
                "无效活动代币期次或空目录",
            )?;
            for (item, stages) in items {
                RuleError::internal_if(!ident(&item) || stages.is_empty(), "无效活动代币或空关卡")?;
                for (stage, amounts) in stages {
                    RuleError::internal_if(
                        !ident(&stage) || amounts.iter().all(Option::is_none),
                        "无效活动代币关卡或未指定条件",
                    )?;
                    for (i, amount) in amounts.into_iter().enumerate() {
                        if let Some(n) = amount {
                            let key = (edition.clone(), stage.clone(), 3, i == 0, item.clone());
                            RuleError::internal_if(
                                n <= 0 || fixed.insert(key, (n, true)).is_some(),
                                "活动代币定额无效或重复",
                            )?;
                        }
                    }
                }
            }
        }
        for (mode, editions) in &data.mode_pools {
            RuleError::internal_if(!ident(mode), "data/drop.json: 奖池名称无效")?;
            for (edition, choices) in editions {
                RuleError::internal_if(
                    !ident(edition) || choices.is_empty(),
                    "data/drop.json: 奖池期次或候选无效",
                )?;
                let mut ids = BTreeSet::new();
                let mut total = 0u64;
                for (weight, item, qty) in choices {
                    RuleError::internal_if(
                        *weight == 0
                            || item.as_deref().is_some_and(|id| !ident(id))
                            || (item.is_some() && *qty <= 0)
                            || (item.is_none() && *qty != 0)
                            || !ids.insert((item, qty)),
                        "data/drop.json: 奖池权重、数量或空奖无效",
                    )?;
                    total = total.checked_add(*weight).or_internal("奖池总权重溢出")?;
                }
                if mode == "voucher.singleMaterial" {
                    RuleError::internal_if(
                        total < data.minimum_samples
                            || choices.iter().any(|(_, i, q)| i.is_none() || *q != 1),
                        "data/drop.json: 单件补给箱缺少完整的有效单选样本",
                    )?;
                }
            }
        }
        for (mode, fields) in &data.bundles {
            RuleError::internal_if(!ident(mode), "无效的组合掉落域")?;
            for (id, opts) in fields {
                let mut total = 0u64;
                RuleError::internal_if(!ident(id) || opts.is_empty(), "无效的组合掉落关卡或空池")?;
                let mut combos = BTreeSet::new();
                for (weight, items) in opts {
                    let set = items.iter().map(|(id, _)| id).collect::<BTreeSet<_>>();
                    let mut sorted = items.clone();
                    sorted.sort();
                    RuleError::internal_if(
                        *weight == 0
                            || items.len() > 128
                            || set.len() != items.len()
                            || !combos.insert(sorted)
                            || items.iter().any(|(id, q)| !ident(id) || *q <= 0),
                        "无效的组合掉落权重或奖励",
                    )?;
                    total = total.checked_add(*weight).or_internal("组合掉落权重溢出")?;
                }
            }
        }
        Ok(Self {
            releases,
            minimum: data.minimum_samples,
            stages,
            fixed,
            modes: data.mode_pools,
            bundles: data.bundles,
            unweighted: data.unweighted,
        })
    }

    pub fn same_release(&self, pkg: &Package) -> bool {
        // Custom layouts need their own authored rewards; a standalone FBO has no verified release identity.
        pkg.custom_content_summary().is_none()
            && pkg.release.as_ref().is_some_and(|r| {
                r.client_version
                    .as_ref()
                    .zip(r.res_version.as_ref())
                    .is_some_and(|(client, res)| {
                        self.releases.iter().any(|(c, v)| c == client && v == res)
                    })
            })
    }

    pub fn all_windows(&self) -> impl Iterator<Item = (&str, &Window)> {
        self.stages
            .iter()
            .flat_map(|(id, windows)| windows.iter().map(move |w| (id.as_str(), w)))
    }

    pub fn sample_minimum(&self) -> u64 {
        self.minimum
    }

    pub fn fixed_count(
        &self,
        pkg: &Package,
        edition: &str,
        stage: &str,
        rank: i64,
        first: bool,
        item: &str,
    ) -> Option<i64> {
        self.fixed
            .get(&(
                edition.to_owned(),
                stage.to_owned(),
                rank,
                first,
                item.to_owned(),
            ))
            .and_then(|&(n, scoped)| {
                if scoped {
                    stage_scope(pkg, edition, stage, item)
                } else {
                    self.same_release(pkg)
                }
                .then_some(n)
            })
    }

    pub fn fixed_rows<'a>(
        &'a self,
        pkg: &'a Package,
        edition: &'a str,
        stage: &'a str,
    ) -> impl Iterator<Item = (i64, bool, &'a str, i64)> + 'a {
        self.fixed
            .range(
                (
                    edition.to_owned(),
                    stage.to_owned(),
                    i64::MIN,
                    false,
                    String::new(),
                )..,
            )
            .take_while(move |((e, s, ..), _)| e == edition && s == stage)
            .filter_map(move |((_, _, r, first, id), &(n, scoped))| {
                let legal = if scoped {
                    stage_scope(pkg, edition, stage, id)
                } else {
                    self.same_release(pkg)
                };
                legal.then_some((*r, *first, id.as_str(), n))
            })
    }

    pub fn window(
        &self,
        pkg: &Package,
        stage: &StandardBattleStage,
        zone: &str,
        now: i64,
    ) -> Result<&Window, &'static str> {
        if !self.same_release(pkg) {
            return Err("unmatchedRelease");
        }
        let windows = self.stages.get(&stage.stage_id).ok_or("missingSamples")?;
        let t = now.checked_mul(1000).ok_or("outsideWindow")?;
        let w = windows
            .iter()
            .find(|w| w.zone == zone && w.start <= t && w.end.is_none_or(|e| t < e))
            .ok_or("zoneOrWindowMismatch")?;
        if w.samples < self.minimum {
            return Err("insufficientSamples");
        }
        Ok(w)
    }
}

pub fn fixed(
    pkg: &Package,
    edition: &str,
    stage: &str,
    rank: i64,
    first: bool,
    item: &str,
) -> Option<i64> {
    let p = pkg.rule_input::<DropPatterns>()?;
    p.fixed_count(pkg, edition, stage, rank, first, item)
}

pub fn mode_pool<'a>(
    pkg: &'a Package,
    mode: &str,
    edition: &str,
) -> Option<&'a [(u64, Option<String>, i64)]> {
    let p = pkg.rule_input::<DropPatterns>()?;
    p.same_release(pkg)
        .then(|| p.modes.get(mode)?.get(edition).map(Vec::as_slice))
        .flatten()
}

pub fn bundle_pool<'a>(
    pkg: &'a Package,
    mode: &str,
    key: &str,
) -> Option<&'a [(u64, Vec<(String, i64)>)]> {
    let p = pkg.rule_input::<DropPatterns>()?;
    p.same_release(pkg)
        .then(|| p.bundles.get(mode)?.get(key).map(Vec::as_slice))
        .flatten()
}

pub fn lacks_weights(pkg: &Package, mode: &str, key: &str) -> bool {
    pkg.rule_input::<DropPatterns>().is_some_and(|p| {
        p.same_release(pkg)
            && p.unweighted
                .get(mode)
                .is_some_and(|rows| rows.contains(key))
    })
}

pub fn stage_scope(pkg: &Package, edition: &str, stage: &str, item: &str) -> bool {
    if pkg.custom_content_summary().is_some() {
        return false;
    }
    struct NativeActivityStages {
        zones: BTreeMap<String, String>,
        retro: BTreeMap<String, BTreeSet<String>>,
    }
    let Some(scope) = pkg.record("activity_table", "BasicInfo", edition) else {
        return false;
    };
    if scope.str("Id").is_some_and(|s| s != edition)
        || !dtnext_data::record::strings(pkg.record_string_list(
            "activity_table",
            "ActivityItems",
            edition,
        ))
        .any(|v| v == item)
    {
        return false;
    }
    let Some(native) = pkg.record("stage_table", "Stages", stage) else {
        return false;
    };
    if native.str("StageId").is_some_and(|id| id != stage) {
        return false;
    }
    let Some(zone) = native.str("ZoneId") else {
        return false;
    };
    if native.str("LevelId").is_some_and(|level| {
        let mut p = level.split('/');
        p.next()
            .is_some_and(|s| s.eq_ignore_ascii_case("Activities"))
            && p.next() == Some(edition)
            && p.next().is_some()
    }) {
        return true;
    }
    let links = pkg.cached_projection(|| {
        let mut x = NativeActivityStages {
            zones: BTreeMap::new(),
            retro: BTreeMap::new(),
        };
        if let Some(root) = pkg.root_record("activity_table", "clz_Torappu_ActivityTable") {
            for r in root.records("ZoneToActivity") {
                if let Some((z, a)) = r.str("Key").zip(r.str("Value")) {
                    x.zones.insert(z.to_owned(), a.to_owned());
                }
            }
        }
        if let Some(root) = pkg.root_record("retro_table", "clz_Torappu_RetroStageTable") {
            for r in root.records("ZoneToRetro") {
                let Some((z, a)) = r.str("Key").zip(r.str("Value")) else {
                    continue;
                };
                if let Some(info) = pkg.record("retro_table", "RetroActList", a) {
                    let list = dtnext_data::record::strings(info.list("LinkedActId"))
                        .map(str::to_owned)
                        .collect::<BTreeSet<_>>();
                    x.retro.insert(z.to_owned(), list);
                }
            }
        }
        x
    });
    links.zones.get(zone).is_some_and(|a| a == edition)
        || pkg
            .record("retro_table", "StageList", stage)
            .and_then(|r| r.str("ZoneId"))
            .and_then(|z| links.retro.get(z))
            .is_some_and(|set| set.contains(edition))
}
