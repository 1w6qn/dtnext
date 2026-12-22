use super::content::{BandRefRow, RogueTables, band_ref_rows};
use super::{buff_unlocked, common, development};
use dtnext_rules_core::prelude::*;
use dtnext_data::{record::key_values, Package};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

struct GrowthNode {
    id: String,
    minimum_grade: Option<i64>,
    enroll: Option<String>,
}

enum Condition {
    Initial,
    Other,
    Development(Option<GrowthNode>),
    Goal(Goal),
}

enum Progress {
    Lineup(Vec<&'static str>),
    Ending,
    Counter(&'static str),
}

struct Goal {
    progress: Progress,
    target: i64,
    enroll: Option<String>,
}

fn profession(text: &str) -> Option<&'static str> {
    Some(match text {
        "先锋" => "PIONEER",
        "近卫" => "WARRIOR",
        "重装" => "TANK",
        "辅助" => "SUPPORT",
        "医疗" => "MEDIC",
        "狙击" => "SNIPER",
        "特种" => "SPECIAL",
        "术师" => "CASTER",
        _ => return None,
    })
}

fn goal(theme: &str, text: &str) -> Option<Goal> {
    let normalized = text.replace(char::is_whitespace, "");
    if let Some((target, roles)) = normalized
        .strip_prefix("拥有合计至少")
        .and_then(|rest| rest.strip_suffix("干员完成游戏结局"))
        .and_then(|rest| rest.split_once('名'))
    {
        let roles = roles.split(['、', '或']).map(profession).collect::<Option<Vec<_>>>()?;
        let target: i64 = target.parse().ok()?;
        return (target > 0 && !roles.is_empty()).then_some(Goal { progress: Progress::Lineup(roles), target, enroll: None });
    }
    expanded_goal(theme, &normalized)
}

fn expanded_goal(theme: &str, text: &str) -> Option<Goal> {
    let (number, condition) = text.strip_prefix("【内容拓展·")?.split_once("】后，")?;
    let index = match number { "一" => 1, "二" => 2, "三" => 3, _ => return None };
    let enroll = Some(format!("{theme}_enroll_{index}"));
    if condition == "完成一次游戏结局" {
        return Some(Goal { progress: Progress::Ending, target: 1, enroll });
    }
    let body = condition.strip_prefix("在多局游戏中累计")?;
    [
        ("在诡意行商消费", "源石锭", "merchantGold"),
        ("获得收藏品", "次", "relics"),
        ("重新投钱", "次", "redraws"),
        ("获取非初始厉钱", "次", "lowCoins"),
    ].into_iter().find_map(|(left, right, counter)| {
        let target: i64 = body.strip_prefix(left)?.strip_suffix(right)?.parse().ok()?;
        (target > 0).then(|| Goal { progress: Progress::Counter(counter), target, enroll: enroll.clone() })
    })
}

pub(super) struct BandRules(BTreeMap<&'static str, BTreeMap<String, Condition>>);

pub(super) fn for_package(pkg: &Package) -> Arc<BandRules> {
    pkg.cached_projection(|| {
        let mut themes = BTreeMap::new();
        for (theme, prefix, left, right) in [
            ("rogue_2", "认知塑造中解锁", '【', '】'),
            ("rogue_3", "文化比较中解锁", '【', '】'),
            ("rogue_4", "历史重构中解锁", '【', '】'),
            ("rogue_5", "古今学识中解锁", '《', '》'),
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
            let items: BTreeMap<_, _> = key_values(detail.list("Items")).collect();
            let refs: BTreeMap<_, _> = band_ref_rows(&detail).into_iter().collect();
            let mut bands = BTreeMap::new();
            for (&id, row) in &items {
                if pkg.enum_name("enum__Torappu_RoguelikeGameItemType", row.i64_or_zero("Type")) != Some("BAND") {
                    continue;
                }
                let internal_variant = matches!(theme, "rogue_4" | "rogue_5") && refs.get(id)
                    .is_some_and(|r| r.band_level == 0 && r.normal_band_id != id);
                let condition = match row.str("UnlockCondDesc") {
                    _ if internal_variant => Condition::Other,
                    Some("") => Condition::Initial,
                    None if !row.has("UnlockCondDesc") && pkg.class(row.class_name())
                        .and_then(|class| class.field("UnlockCondDesc"))
                        .is_some_and(|field| field.kind == dtnext_data::schema::Kind::Str) => Condition::Initial,
                    Some(text) if text.starts_with(prefix) => {
                        let remainder = text.strip_prefix(prefix).unwrap_or_default();
                        let name = if theme == "rogue_5" && remainder.starts_with(left) && remainder.ends_with(right) {
                            Some(remainder.to_owned()) // The book title itself includes the brackets.
                        } else if theme == "rogue_4" && remainder.is_empty() {
                            refs.get(id).filter(|row| matches!(row.band_level, 1 | 2)).and_then(|reference| {
                                let name = items.get(reference.normal_band_id.as_str())?.nonempty_str("Name")?;
                                if row.nonempty_str("Name") != Some(name) {
                                    return None;
                                }
                                let suffix = if reference.band_level == 2 { "II" } else { "" };
                                Some(format!("{name}强化{suffix}"))
                            })
                        } else {
                            remainder.strip_prefix(left).and_then(|s| s.strip_suffix(right))
                                .filter(|s| !s.is_empty() && !s.contains([left, right])).map(str::to_owned)
                        };
                        let node = name.as_deref().and_then(|name| names.get(name).copied().flatten())
                            .and_then(|(id, row)| {
                                let minimum_grade = if matches!(theme, "rogue_4" | "rogue_5" | "rogue_6") {
                                    match pkg.enum_name("enum__Torappu_RoguelikeCommonDevelopmentNodeType", row.i64_or_zero("NodeType"))? {
                                        "DIFFICULTY" => Some(development?.dict_record("DevelopmentsDifficultyNodeInfos", id)?
                                            .i64("EnableGrade").filter(|grade| *grade >= 0)?),
                                        "NORMAL" | "KEY" => None,
                                        _ => return None,
                                    }
                                } else { None };
                                Some(GrowthNode { id: id.to_owned(), minimum_grade, enroll: row.nonempty_str("EnrollId").map(str::to_owned) })
                            });
                        Condition::Development(node)
                    }
                    Some(text) if matches!(theme, "rogue_4" | "rogue_5") =>
                        goal(theme, text).map(Condition::Goal).unwrap_or(Condition::Other),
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


pub(super) fn uses_authored_bands(theme: &str) -> bool {
    matches!(theme, "rogue_4" | "rogue_5")
}

fn growth_open(node: &GrowthNode, detail: &Record<'_>, outer: &Value, now: i64) -> bool {
    common::enrollment_open(detail, node.enroll.as_deref(), now)
        && buff_unlocked(outer.pointer("/buff/unlocked"), &node.id)
}

impl BandRules {
    /// Offer one member of each family at its original base position. The
    /// package's Init row is still authoritative for this run's whitelist.
    pub(super) fn opening(
        &self, theme: &str, detail: &Record<'_>, init: &Record<'_>, outer: &Value,
        now: i64, mastery: Option<&str>,
    ) -> Vec<String> {
        let refs: BTreeMap<_, _> = band_ref_rows(detail).into_iter().collect();
        let candidates = super::content::vec_strings(init, "InitialBandRelic");
        let grade = init.i64_or_zero("ModeGrade");
        let accessible = |id: &str| {
            let slot = &outer["collect"]["band"][id];
            let saved = slot["state"].i64_or_zero() > 0;
            match self.condition(theme, id) {
                Some(Condition::Initial) => true,
                Some(Condition::Development(Some(node))) =>
                    growth_open(node, detail, outer, now) && node.minimum_grade.is_none_or(|min| grade >= min),
                Some(Condition::Goal(goal)) => saved && common::enrollment_open(detail, goal.enroll.as_deref(), now),
                Some(Condition::Development(None)) => false,
                _ => saved || Some(id) == mastery,
            }
        };
        let mut best = BTreeMap::<&str, (i64, &str)>::new();
        for id in &candidates {
            let reference = refs.get(id);
            let family = reference.map(|r| r.normal_band_id.as_str()).filter(|id| !id.is_empty()).unwrap_or(id);
            let rank = reference.map_or(0, |r| r.band_level);
            if rank == 0 && family != id || !accessible(id) || (family != id && !accessible(family)) {
                continue;
            }
            if best.get(family).is_none_or(|(found, _)| *found < rank) {
                best.insert(family, (rank, id));
            }
        }
        let mut choices = Vec::new();
        for id in &candidates {
            let reference = refs.get(id);
            let family = reference.map(|r| r.normal_band_id.as_str()).filter(|id| !id.is_empty()).unwrap_or(id);
            if id == family {
                if let Some((_, choice)) = best.remove(family) {
                    choices.push(choice.to_owned());
                }
            }
        }
        // The e79 families all include their base. Keep the authored order
        // if a future package supplies just a single eligible variant.
        for id in &candidates {
            if best.values().any(|(_, choice)| *choice == id) {
                choices.push(id.clone());
            }
        }
        choices
    }

    pub(super) fn sync_outer(
        &self, theme: &str, detail: &Record<'_>, outer: &mut Value, now: i64,
    ) {
        if !uses_authored_bands(theme) { return; }
        let Some(rows) = self.0.get(theme) else { return };
        for (id, condition) in rows {
            let earned = match condition {
                Condition::Development(Some(node)) => growth_open(node, detail, outer, now),
                Condition::Goal(Goal { progress: Progress::Ending, enroll: Some(enroll), .. }) => {
                    let release = detail.dict_record("Enrolls", enroll).and_then(|row| row.i64("EnrollTime"));
                    release.is_some_and(|release| now >= release && outer["record"]["history"].array_items().any(|row| {
                        row["mode"] == "NORMAL" && row["result"].as_i64() == Some(1)
                            && row["endTs"].i64_or_zero() >= release
                            && row["ending"].as_str().is_some_and(|ending| detail.dict_record("Endings", ending).is_some())
                    }))
                }
                Condition::Initial => true,
                _ => false,
            };
            if earned {
                let slot = &mut outer["collect"]["band"][id];
                if slot["state"].i64_or_zero() == 0 {
                    *slot = json!({"state":1,"progress":null});
                }
            }
        }
    }

    pub(super) fn record_run(
        &self, state: &mut PlayerState, pkg: &Package, theme: &str, detail: &Record<'_>,
        current: &Value, outer: &mut Value, success: bool, now: i64,
    ) {
        if !uses_authored_bands(theme) || current["game"]["mode"] != "NORMAL" { return; }
        let Some(rows) = self.0.get(theme) else { return };
        let counters = crate::ext::ext_get(state, &["rlv2", "run", "bandProgress"]).unwrap_or_default();
        let professions = success.then(|| current["troop"]["chars"].object_values()
            .filter_map(|char| common::member_profession(pkg, char)).collect::<Vec<_>>()).unwrap_or_default();
        for (id, condition) in rows {
            let Condition::Goal(goal) = condition else { continue };
            let release = match goal.enroll.as_deref() {
                Some(enroll) => {
                    let Some(start) = detail.dict_record("Enrolls", enroll).and_then(|row| row.i64("EnrollTime"))
                        .filter(|&start| now >= start) else { continue };
                    Some(start)
                }
                None => None,
            };
            let slot = &mut outer["collect"]["band"][id];
            if slot["state"].i64_or_zero() > 0 { continue; }
            let previous = slot["progress"][0].i64_or_zero();
            let count = match &goal.progress {
                Progress::Lineup(roles) if success => previous.max(common::count_professions(&professions, roles)),
                Progress::Ending if success => goal.target,
                Progress::Counter(key) if release.is_none_or(|start| current["game"]["start"].as_i64().is_some_and(|ts| ts >= start)) =>
                    previous.saturating_add(counters[key].i64_or_zero().max(0)),
                _ => continue,
            }.min(goal.target);
            *slot = json!({"state":i64::from(count >= goal.target),"progress":[count,goal.target]});
        }
    }
}

pub(super) fn sync_theme(state: &mut PlayerState, pkg: &Package, theme: &str, detail: &Record<'_>, now: i64) -> RuleResult {
    if !uses_authored_bands(theme) { return Ok(()); }
    let path = ["rlv2", "outer", theme];
    let Some(before) = state.get(&path).filter(Value::is_object) else { return Ok(()); };
    let mut outer = before.clone();
    for_package(pkg).sync_outer(theme, detail, &mut outer, now);
    if outer != before { state.set_value(&path, outer)?; }
    Ok(())
}
