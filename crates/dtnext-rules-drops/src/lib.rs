use dtnext_data::Package;
use std::collections::{BTreeMap, BTreeSet};

mod catalog;

type FixedDrops = BTreeMap<(String, String, i64, bool, String), (i64, bool)>;
type ModePools = BTreeMap<String, BTreeMap<String, Vec<(u64, Option<String>, i64)>>>;
type Bundles = BTreeMap<String, BTreeMap<String, Vec<(u64, Vec<(String, i64)>)>>>;

pub struct Window {
    pub zone: String,
    pub start: i64,
    pub end: Option<i64>,
    pub samples: u64,
    pub minimum_samples: Option<u64>,
    pub items: Vec<String>,
    pub outcomes: Vec<(u64, Vec<(usize, i64)>)>,
}

pub struct DropPatterns {
    releases: BTreeSet<(String, String)>,
    permanent_stage_releases: BTreeSet<(String, String)>,
    minimum: u64,
    stages: BTreeMap<String, Vec<Window>>,
    fixed: FixedDrops,
    modes: ModePools,
    bundles: Bundles,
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

impl DropPatterns {
    pub fn same_release(&self, pkg: &Package) -> bool {
        Self::matches(pkg, &self.releases)
    }

    fn matches(pkg: &Package, releases: &BTreeSet<(String, String)>) -> bool {
        // Custom layouts need their own authored rewards; a standalone FBO has no verified release identity.
        pkg.custom_content_summary().is_none()
            && pkg.release.as_ref().is_some_and(|r| {
                r.client_version
                    .as_ref()
                    .zip(r.res_version.as_ref())
                    .is_some_and(|(client, res)| {
                        releases.iter().any(|(c, v)| c == client && v == res)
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
        stage_id: &str,
        zone: &str,
        now: i64,
    ) -> Result<&Window, &'static str> {
        // 关卡与区域表相同的热更只复用主线与资源关样本，不放行活动定额和其他奖池。
        let permanent = (stage_id.starts_with("main_") && zone.starts_with("main_"))
            || (stage_id.starts_with("wk_") && zone.starts_with("weekly_"));
        if !self.same_release(pkg) && !(permanent && Self::matches(pkg, &self.permanent_stage_releases)) {
            return Err("unmatchedRelease");
        }
        let windows = self.stages.get(stage_id).ok_or("missingSamples")?;
        let t = now.checked_mul(1000).ok_or("outsideWindow")?;
        let w = windows
            .iter()
            .find(|w| w.zone == zone && w.start <= t && w.end.is_none_or(|e| t < e))
            .ok_or("zoneOrWindowMismatch")?;
        // 已核对单项统计的历史窗口可单独配置门槛，不把单项统计计入逐局频数。
        if w.samples < w.minimum_samples.unwrap_or(self.minimum) {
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

pub fn draw_mode<'a>(
    choices: &'a [(u64, Option<String>, i64)],
    rng: &mut impl rand::Rng,
) -> Option<(&'a str, i64)> {
    let mut draw = rng.gen_range(0..choices.iter().map(|(n, _, _)| n).sum::<u64>());
    for (weight, item, qty) in choices {
        if draw < *weight {
            return item.as_deref().map(|id| (id, *qty));
        }
        draw -= *weight;
    }
    None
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
    if scope.str("Id") != Some(edition)
        || !dtnext_data::record::strings(pkg.list(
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
    if native.str("StageId") != Some(stage) {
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
        if let Some(root) = pkg.root("activity_table") {
            for r in root.records("ZoneToActivity") {
                if let Some((z, a)) = r.str("Key").zip(r.str("Value")) {
                    x.zones.insert(z.to_owned(), a.to_owned());
                }
            }
        }
        if let Some(root) = pkg.root("retro_table") {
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
