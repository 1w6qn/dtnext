use crate::{common, content, rogue_2_archive};
use dtnext_data::record::{key_values, strings};
use dtnext_rules_core::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Catalogue {
    branches: BTreeMap<&'static str, BTreeMap<String, i64>>,
    buff_aliases: BTreeMap<String, String>,
    copper_groups: BTreeSet<String>,
    tools: BTreeSet<String>,
}

struct Catalogues(BTreeMap<String, RuleResult<Catalogue>>);

fn catalogues(pkg: &Package) -> std::sync::Arc<Catalogues> {
    pkg.cached_projection(|| {
        let details = pkg.rogue_root().and_then(|root| root.list("Details"));
        Catalogues(key_values(details).map(|(theme, detail)| {
            (theme.to_owned(), Catalogue::load(&detail, pkg.rogue_module(theme)))
        }).collect())
    })
}

fn section<'a>(collect: &'a mut Value, kind: &str) -> &'a mut Value {
    match kind {
        "totem" | "affix" => &mut collect["totem"][kind],
        "main" | "sub" => &mut collect["weather"][kind],
        _ => &mut collect[kind],
    }
}

impl Catalogue {
    fn add(&mut self, kind: &'static str, id: &str, start: i64) {
        self.branches.entry(kind).or_default().insert(id.to_owned(), start);
    }

    fn load(detail: &Record<'_>, module: Option<Record<'_>>) -> RuleResult<Self> {
        let mut index = Self::default();
        let archive = detail.table("ArchiveComp").or_internal("集成战略图鉴缺失")?;
        let release = |row: &Record<'_>| -> RuleResult<i64> {
            let Some(id) = row.nonempty_str("EnrollId").or_else(|| row.nonempty_str("EnrollConditionId")) else {
                return Ok(i64::MIN);
            };
            detail.dict_record("Enrolls", id).and_then(|r| r.i64("EnrollTime"))
                .or_internal("图鉴条目缺少开放时间")
        };
        for (kind, list, branch) in [
            ("Capsule", "Capsule", "capsule"),
            ("Totem", "Totem", "totem"),
            ("Chaos", "Chaos", "chaos"),
            ("Fragment", "Fragment", "fragment"),
            ("Disaster", "Disasters", "disaster"),
            ("Wrath", "Wraths", "wrath"),
            ("Scrap", "Scraps", "scrap"),
        ] {
            for (id, row) in key_values(archive.table(kind).and_then(|group| group.list(list))) {
                let start = release(&row)?;
                let branch = if branch == "totem"
                    && row.enum_name("Type", "enum__Torappu_ActArchiveTotemType") == Some("AFFIX")
                { "affix" } else { branch };
                index.add(branch, id, start);
                if branch == "chaos" {
                    if let Some(upgrade) = module.and_then(|r| r.table("Chaos"))
                        .and_then(|r| r.dict_record("ChaosDatas", id))
                        .and_then(|r| r.nonempty_str("NextChaosId"))
                    {
                        index.add(branch, upgrade, start);
                    }
                }
            }
        }
        for (id, item) in key_values(detail.list("Items")) {
            match content::item_type_name(&item) {
                Some("ACTIVE_TOOL") => {
                    index.add("activeTool", id, i64::MIN);
                    index.tools.insert(id.to_owned());
                }
                Some("EXPLORE_TOOL") => { index.tools.insert(id.to_owned()); }
                _ => {}
            }
        }
        for field in ["VariationData", "FusionData", "SquadBuffData"] {
            for (id, _) in key_values(detail.list(field)) {
                index.add("buff", id, i64::MIN);
            }
        }
        let mut mutations = BTreeMap::new();
        for (id, row) in key_values(detail.list("CharBuffData")) {
            match row.enum_name("BuffType", "enum__Torappu_RoguelikeGameCharBuffType") {
                Some("MUTATION") => {
                    // 同名同图标的排异替代项共用图鉴，强化排异有独立名称。
                    let identity = (row.str("OuterName"), row.str("IconId"));
                    let canonical = *mutations.entry(identity).or_insert(id);
                    if canonical != id {
                        index.buff_aliases.insert(id.to_owned(), canonical.to_owned());
                        continue;
                    }
                }
                Some("FROM_RELIC") => {}
                _ => continue,
            }
            index.add("buff", id, i64::MIN);
        }
        if let Some(weather) = module.and_then(|r| r.table("Weather")) {
            for (field, kind) in [("MainWeatherData", "main"), ("SubWeatherData", "sub")] {
                for (id, _) in key_values(weather.list(field)) {
                    let entry = archive.table("Weather").and_then(|r| r.dict_record("Weathers", id))
                        .or_internal("气象图鉴缺少对应条目")?;
                    index.add(kind, id, release(&entry)?);
                }
            }
        }
        if let Some(copper) = module.and_then(|r| r.table("Copper")) {
            let coins: BTreeMap<_, _> = key_values(copper.list("CopperData")).collect();
            let groups: BTreeMap<_, _> = key_values(archive.table("Copper").and_then(|r| r.list("Coppers"))).collect();
            for (key, group) in &groups {
                index.copper_groups.insert((*key).to_owned());
                let start = release(group)?;
                for id in strings(group.list("CoppersInGroup")) {
                    let coin = coins.get(id).or_internal("通宝图鉴缺少实体")?;
                    let mut time = start;
                    if let Some(kind) = coin.nonempty_str("GildTypeId") {
                        time = time.max(release(groups.get(kind).or_internal("通宝品相缺少图鉴配置")?)?);
                    }
                    index.add("copper", id, time);
                }
            }
        }
        Ok(index)
    }

    fn seed(&self, collect: &mut Value, now: i64) {
        if let Some(coins) = collect["copper"].as_object_mut() {
            coins.retain(|id, _| !self.copper_groups.contains(id));
        }
        for id in &self.tools {
            if let Some(old) = collect["relic"].as_object_mut().and_then(|entries| entries.remove(id)) {
                if old["state"] == 2 && self.branches.get("activeTool").is_some_and(|items| items.contains_key(id)) {
                    collect["activeTool"][id] = json!({"state":2,"progress":null});
                }
            }
        }
        for (&kind, entries) in &self.branches {
            let rows = section(collect, kind);
            for (id, start) in entries {
                if *start > now { continue; }
                if rows[id]["state"].as_i64().is_none() {
                    rows[id] = json!({"state":1,"progress":null});
                } else if rows[id]["progress"].as_array().is_some_and(Vec::is_empty) {
                    rows[id]["progress"] = Value::Null;
                }
            }
        }
    }

    fn attain(
        &self, collect: &mut Value, kind: &'static str, id: &str, now: i64,
    ) -> bool {
        let id = if kind == "buff" { self.buff_aliases.get(id).map_or(id, String::as_str) } else { id };
        if !self.branches.get(kind).and_then(|rows| rows.get(id)).is_some_and(|start| *start <= now) {
            return false;
        }
        let entry = &mut section(collect, kind)[id];
        if entry["state"] == 2 { return false; }
        *entry = json!({"state":2,"progress":null});
        true
    }
}

impl Catalogues {
    fn theme(&self, theme: &str) -> RuleResult<&Catalogue> {
        self.0.get(theme).or_internal("缺少集成战略主题图鉴")?.as_ref().map_err(Clone::clone)
    }
}

pub fn sync_collections(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    crate::rogue_1_opening::sync_initial_access(state, pkg, now)?;
    for theme in state.object_keys(&["rlv2", "outer"]).unwrap_or_default() {
        if pkg.rogue_topic(&theme).and_then(|row| row.i64("StartTime")).is_some_and(|ts| ts <= now) {
            sync_theme(state, pkg, &theme, now)?;
            crate::monthly::initialise_theme_missions(state, pkg, &theme, now)?;
        }
    }
    Ok(())
}

pub(crate) fn sync_theme(state: &mut PlayerState, pkg: &Package, theme: &str, now: i64) -> RuleResult {
    let detail = common::theme_detail(pkg, theme)?;
    let Some(mut outer) = state.get(&["rlv2", "outer", theme]).filter(Value::is_object) else { return Ok(()) };
    let before = outer["collect"].clone();
    catalogues(pkg).theme(theme)?.seed(&mut outer["collect"], now);
    super::endbook::sync_entries(pkg, &detail, &mut outer["collect"], now);
    match theme {
        "rogue_2" => rogue_2_archive::project(state, pkg, &detail, &mut outer, now),
        "rogue_1" | "rogue_3" | "rogue_4" | "rogue_5" => super::relics::project(state, &detail, theme, &mut outer, now)?,
        _ => {}
    }
    if before != outer["collect"] {
        state.set_value(&["rlv2", "outer", theme, "collect"], &outer["collect"])?;
    }
    Ok(())
}

fn symbols(current: &Value) -> impl Iterator<Item = &str> {
    let variations = current["map"]["zones"].object_values()
        .flat_map(|zone| zone["variation"].array_items());
    let char_buffs = current["troop"]["chars"].object_values()
        .flat_map(|member| member["charBuff"].array_items());
    variations.chain(char_buffs).chain(current["buff"]["squadBuff"].array_items())
        .filter_map(Value::as_str)
}

pub(crate) fn note_symbols(state: &mut PlayerState, current: &Value) -> RuleResult {
    for id in symbols(current) {
        crate::settle::note_discovery(state, "buff", id)?;
    }
    Ok(())
}

pub(crate) fn record(
    pkg: &Package, theme: &str, current: &Value, seen: &Value, collect: &mut Value, now: i64,
) -> RuleResult<Vec<(&'static str, String)>> {
    let all = catalogues(pkg);
    let index = all.theme(theme)?;
    let mut rewards = Vec::new();
    for &kind in index.branches.keys() {
        let ids = seen[kind].object_entries().map(|(id, _)| id.as_str());
        for id in ids {
            if index.attain(collect, kind, id, now) && matches!(kind, "activeTool" | "fragment" | "totem") {
                rewards.push((kind, id.to_owned()));
            }
        }
    }
    for id in symbols(current) {
        index.attain(collect, "buff", id, now);
    }
    if let Some(id) = current["inventory"]["trap"]["id"].as_str() {
        if index.attain(collect, "activeTool", id, now) {
            rewards.push(("activeTool", id.to_owned()));
        }
    }
    Ok(rewards)
}
