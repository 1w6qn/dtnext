use super::content::{BandRefRow, RogueTables};
use super::{buff_unlocked, development};
use dtnext_data::{record::key_values, Package};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

struct GrowthNode {
    id: String,
    minimum_grade: Option<i64>,
}

enum Condition {
    Initial,
    Other,
    Development(Option<GrowthNode>),
}

pub(super) struct BandRules(BTreeMap<&'static str, BTreeMap<String, Condition>>);

pub(super) fn for_package(pkg: &Package) -> Arc<BandRules> {
    pkg.cached_projection(|| {
        let mut themes = BTreeMap::new();
        for (theme, prefix, left, right) in [
            ("rogue_2", "认知塑造中解锁", '【', '】'),
            ("rogue_3", "文化比较中解锁", '【', '】'),
            ("rogue_6", "生命游戏中激活", '“', '”'),
        ] {
            let Some(detail) = pkg.rogue_detail(theme) else { continue };
            let development = development::theme_data(pkg, theme);
            let mut names = BTreeMap::new();
            for (id, row) in key_values(development.and_then(|data| data.list("Developments"))) {
                if let Some(name) = row.nonempty_str("BuffName") {
                    names.entry(name).and_modify(|unique| *unique = None).or_insert(Some((id, row)));
                }
            }
            let mut bands = BTreeMap::new();
            for (id, row) in key_values(detail.list("Items")) {
                if pkg.enum_name("enum__Torappu_RoguelikeGameItemType", row.i64_or_zero("Type")) != Some("BAND") {
                    continue;
                }
                let condition = match row.str("UnlockCondDesc") {
                    Some("") => Condition::Initial,
                    None if !row.has("UnlockCondDesc") && pkg.class(row.class_name())
                        .and_then(|class| class.field("UnlockCondDesc"))
                        .is_some_and(|field| field.kind == dtnext_data::schema::Kind::Str) => Condition::Initial,
                    Some(text) if text.starts_with(prefix) => {
                        let node = text.strip_prefix(prefix).and_then(|s| s.strip_prefix(left))
                            .and_then(|s| s.strip_suffix(right))
                            .filter(|s| !s.is_empty() && !s.contains([left, right]))
                            .and_then(|name| names.get(name).copied().flatten())
                            .and_then(|(id, row)| {
                                let minimum_grade = if theme == "rogue_6" {
                                    match pkg.enum_name("enum__Torappu_RoguelikeCommonDevelopmentNodeType", row.i64_or_zero("NodeType"))? {
                                        "DIFFICULTY" => Some(development?.dict_record("DevelopmentsDifficultyNodeInfos", id)?
                                            .i64("EnableGrade").filter(|grade| *grade >= 0)?),
                                        "NORMAL" | "KEY" => None,
                                        _ => return None,
                                    }
                                } else { None };
                                Some(GrowthNode { id: id.to_owned(), minimum_grade })
                            });
                        Condition::Development(node)
                    }
                    _ => Condition::Other,
                };
                bands.insert(id.to_owned(), condition);
            }
            themes.insert(theme, bands);
        }
        BandRules(themes)
    })
}

impl BandRules {
    fn condition(&self, theme: &str, band: &str) -> Option<&Condition> {
        self.0.get(theme)?.get(band)
    }

    pub(super) fn initial(&self, theme: &str, band: &str) -> bool {
        matches!(self.condition(theme, band), Some(Condition::Initial))
    }

    pub(super) fn is_growth_condition(&self, theme: &str, band: &str) -> bool {
        matches!(self.condition(theme, band), Some(Condition::Development(_)))
    }

    pub(super) fn growth_ownership(&self, theme: &str, band: &str, unlocked: Option<&Value>) -> Option<bool> {
        let Condition::Development(node) = self.condition(theme, band)? else { return None };
        Some(node.as_ref().is_some_and(|node| buff_unlocked(unlocked, &node.id)))
    }

    pub(super) fn owned<'a>(&'a self, theme: &str, unlocked: Option<&'a Value>) -> impl Iterator<Item = &'a str> {
        self.0.get(theme).into_iter().flatten().filter_map(move |(band, condition)| match condition {
            Condition::Development(Some(node)) if buff_unlocked(unlocked, &node.id) => Some(band.as_str()),
            _ => None,
        })
    }

    pub(super) fn upgrade<'a>(
        &self, theme: &str, base: &str, refs: &'a [(String, BandRefRow)], options: &[String],
        unlocked: Option<&Value>, game: &Value,
    ) -> Option<&'a str> {
        let mut level = 0;
        let mut best = None;
        for (id, row) in refs {
            if row.normal_band_id != base || row.band_level <= 0 || row.band_level < level || !options.contains(id) {
                continue;
            }
            let Some(Condition::Development(Some(node))) = self.condition(theme, id) else { continue };
            if !buff_unlocked(unlocked, &node.id)
                || node.minimum_grade.is_some_and(|min| game["mode"] != "NORMAL" || game["modeGrade"].as_i64().is_none_or(|grade| grade < min))
            {
                continue;
            }
            // 两个同级候选没有排序依据，不能用遍历顺序替玩家选分队。
            best = (row.band_level > level).then_some(id.as_str());
            level = row.band_level;
        }
        best
    }
}
