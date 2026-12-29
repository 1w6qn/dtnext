use super::{BTreeMap, BTreeSet, DropPatterns, Package, StageDropEntry, Window};
use rand::Rng;

type Histogram = BTreeMap<i64, u128>;

#[derive(Default)]
pub(super) struct Distributions {
    by_item: BTreeMap<(i64, i64, i64, String), Histogram>,
    by_class: BTreeMap<(i64, i64, i64, String, Option<i64>), Histogram>,
    by_frequency: BTreeMap<(i64, Option<i64>, i64), Histogram>,
}

fn rarity(pkg: &Package, entry: &StageDropEntry) -> Option<i64> {
    pkg.item(&entry.item_id)?.enum_value("Rarity")
}

pub(super) fn eligible(entry: &StageDropEntry) -> bool {
    matches!(entry.item_type.as_str(), "CARD_EXP" | "MATERIAL" | "FURN")
        && matches!(entry.drop_type, 2..=4)
        && matches!(entry.occ_percent, 0..=4)
}

impl Distributions {
    pub(super) fn build(pkg: &Package, patterns: &DropPatterns) -> Self {
        let mut result = Self::default();
        for (id, w) in patterns.all_windows() {
            if w.samples < w.minimum_samples.unwrap_or(patterns.sample_minimum()) {
                continue;
            }
            let Some(info) = pkg.stage(id).and_then(|stage| stage.table("StageDropInfo")) else { continue };
            let entries: Vec<_> = info.records("DisplayDetailRewards")
                .filter_map(StageDropEntry::from_display).filter(eligible).collect();
            for e in &entries {
                let Some(i) = w.items.iter().position(|item| item == &e.item_id) else { continue };
                // 同一 ID 同时出现在常规和额外栏时，合计数不能作为任一栏的样本。
                if entries.iter().any(|other| other.item_id == e.item_id && other.drop_type != e.drop_type) {
                    continue;
                }
                let item = result.by_item.entry((w.rank, e.drop_type, e.occ_percent, e.item_id.clone())).or_default();
                let tier = rarity(pkg, e);
                let rows = counts(w, i);
                for (&qty, &weight) in &rows {
                    *item.entry(qty).or_default() += weight;
                }
                for level in tier.map(Some).into_iter().chain([None]) {
                    let class = result.by_class.entry((w.rank, e.drop_type, e.occ_percent, e.item_type.clone(), level)).or_default();
                    for (&qty, &weight) in &rows {
                        *class.entry(qty).or_default() += weight;
                    }
                }
                // 同一概率档可以借用命中率，不能把材料的件数套给指定家具。
                if e.occ_percent != 0 {
                    for kind in [Some(e.drop_type), None] {
                        let hits = result.by_frequency.entry((w.rank, kind, e.occ_percent)).or_default();
                        for (&qty, &weight) in &rows {
                            *hits.entry(i64::from(qty > 0)).or_default() += weight;
                        }
                    }
                }
            }
        }
        result
    }

    pub(super) fn quantity(&self, pkg: &Package, rank: i64, e: &StageDropEntry, rng: &mut impl Rng) -> i64 {
        let mut grades = std::iter::once(rank).chain((rank != 3).then_some(3));
        let similar = grades.clone().find_map(|grade| {
            let exact = self.by_item.get(&(grade, e.drop_type, e.occ_percent, e.item_id.clone()));
            let class = |tier| self.by_class.get(&(grade, e.drop_type, e.occ_percent, e.item_type.clone(), tier));
            exact.or_else(|| class(rarity(pkg, e))).or_else(|| class(None))
        });
        let weights = similar.or_else(|| {
            grades.find_map(|grade| {
                [Some(e.drop_type), None].into_iter()
                    .find_map(|kind| self.by_frequency.get(&(grade, kind, e.occ_percent)))
            })
        });
        if let Some(weights) = weights {
            let eligible = weights.range(i64::from(e.occ_percent == 0)..);
            let total = eligible.clone().map(|(_, n)| *n).sum::<u128>();
            if total == 0 { return 1; }
            let mut draw = rng.gen_range(0..total);
            for (&quantity, &weight) in eligible {
                if draw < weight { return quantity; }
                draw -= weight;
            }
        }
        // 无同类观测时，只在该展示项可达的结果中等权。必定掉落不含空奖。
        if e.occ_percent == 0 || rng.gen_bool(0.5) { 1 } else { 0 }
    }
}

fn counts(w: &Window, index: usize) -> Histogram {
    let mut histogram = Histogram::new();
    let mut previous = 0;
    for (end, items) in &w.outcomes {
        let qty = items.iter().find(|(i, _)| *i == index).map_or(0, |(_, n)| *n);
        *histogram.entry(qty).or_default() += u128::from(end - previous);
        previous = *end;
    }
    histogram
}

pub(super) fn furniture<'a>(
    pkg: &'a Package, patterns: &DropPatterns, w: &Window, stage: &str, now: i64,
) -> Vec<&'a str> {
    let edition = if w.zone.starts_with("weekly_") || (w.zone.starts_with("main_")
        && !stage.ends_with("#f#") && !stage.starts_with("tr_"))
    {
        None
    } else if let Some((edition, _)) = w.zone.split_once("_zone") {
        Some(edition)
    } else {
        return Vec::new();
    };
    let Some(building) = pkg.root("building_data").and_then(|row| row.table("CustomData")) else {
        return Vec::new();
    };
    let mut pool = BTreeSet::new();
    for id in patterns.furniture_themes(edition, now) {
        let Some(theme) = building.dict_record("Themes", id) else { continue };
        for member in dtnext_data::record::strings(theme.list("Furnitures")) {
            if building.dict_record("Furnitures", member).is_some() {
                pool.insert(member);
            }
        }
    }
    pool.into_iter().collect()
}
