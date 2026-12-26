//! Translate the selected package's incremental difficulty descriptions into executable effects.
//! RuleDesc stacks; the selected row's AddDesc/customized columns do not.
use super::{
    buffs::{BuffSet, EffectContract, OperatorTarget, Phase, Stack, Units},
    content::{RogueTables, customize_data},
    RelicBuff,
};
use dtnext_data::{record::key_values, Package, Record};
use dtnext_rules_core::{RuleError, RuleResult};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

mod shared;
mod themes;

/// Only package indexing is metadata. All effects use the same key/blackboard
/// rows as owned collectibles, without adding an inventory instance.
#[derive(Clone, Default)]
pub(super) struct Effects {
    rows: BuffSet,
    pub(super) indexed: bool,
}

fn binding(key: &str) -> EffectContract<'_> {
    use Phase::*;
    let (phase, buff, param) = match key {
        "deploy" => (Battle, "level_char_limit_add", "value"),
        "enemy.res" => (Battle, "enemy_attribute_add", "magic_resistance"),
        "sanity" => (Opening, "immediate_reward", "count"),
        "scrap.capacity" | "copper.extra" | "copper.replace" | "start.manuscript"
        | "start.negative" | "start.reforged" => (Opening, key, "value"),
        "weather.phase" | "era.phase" | "era.rateUp" | "wrath.phase" | "wrath.strong"
        | "exit.blur" | "exit.noScrap" | "camp.resident" | "chaos.increment" | "chaos.deepen"
        | "ending.enhanced" | "floor.goldLoss" | "sky.more" | "drama.scarlet" => (Map, key, "value"),
        "chaos.imperfect" | "dog.exit" | "failure.support" | "failure.supportStop" => {
            (Settlement, key, "value")
        }
        "route.verticalCost" => (Map, "vertical_route_cost", "delta"),
        "necrosis.received" => (Battle, "char_take_necrosis", "percent"),
        "era.enemy.resist" => (Battle, "era_enemy_damage_resistance", "percent"),
        "copper.redrawSurcharge" => (Copper, key, "value"),
        "shop.ticketSurcharge" => (Shop, key, "value"),
        "mutation.combined" => (Mutation, key, "value"),
        _ => (Battle, key, "value"),
    };
    // Some native descriptions spell values as integer percentages. Their
    // original blackboard stays integer; a fractional consumer scales once.
    EffectContract::new(phase, buff, param, Units::Count, Stack::Sum)
}

impl Effects {
    pub(super) fn project_phase(&self, phase: &str, into: &mut BuffSet) {
        into.append_phase(phase, "difficulty", &self.rows);
    }

    pub(super) fn count(&self, key: &str) -> i64 {
        binding(key).number(&self.rows).unwrap_or_default() as i64
    }
    pub(super) fn enabled(&self, key: &str) -> bool {
        self.count(key) != 0
    }
    pub(super) fn fraction(&self, key: &str) -> f64 {
        self.count(key) as f64 / 100.0
    }
    fn text(&self, phase: &'static str, key: &'static str, param: &str) -> Option<&str> {
        self.rows.iter(phase, key).find_map(|buff| buff.label_value(param))
    }
    pub(super) fn opening_relic(&self) -> Option<&str> {
        self.text("opening", "init_mode_relic", "id")
    }
    pub(super) fn castle_floor_rewards<'a>(
        &'a self, zone: &'a str,
    ) -> impl Iterator<Item = (&'a str, i64)> + 'a {
        self.floor_reward_pools(zone)
    }
    pub(super) fn floor_reward_pools<'a>(
        &'a self, zone: &'a str,
    ) -> impl Iterator<Item = (&'a str, i64)> + 'a {
        self.rows.iter(Phase::EnterFloor.name(), "zone_into_reward_pool")
            .filter(move |buff| buff.label_value("zone") == Some(zone))
            .filter_map(|buff| Some((buff.label_value("pool")?, buff.num("count")? as i64)))
    }
    pub(super) fn gild_grade(&self) -> Option<&str> {
        self.text("copper", "gild.probability", "level")
    }
    pub(super) fn alternate_boss_since(&self) -> Option<i64> {
        EffectContract::new(Phase::Map, "alternate.boss", "since", Units::Count, Stack::First)
            .number(&self.rows).map(|t| t as i64)
    }
    pub(super) fn totem_chance(&self) -> f64 {
        EffectContract::new(Phase::Totem, "totem.affix", "rate", Units::Count, Stack::First)
            .number(&self.rows).unwrap_or_default()
    }
    pub(super) fn recruit_cost(&self, rarity_name: &str, zone: i64, initial: bool) -> i64 {
        let target = OperatorTarget {
            rarity: None,
            rarity_name: Some(rarity_name),
            profession: None,
            sub_profession: None,
        };
        self.rows
            .iter(Phase::Recruit.name(), "recruit_cost")
            .filter(|buff| {
                buff.label_value("rarity").is_some()
                    && target.accepts(buff)
                    && buff.num("min_zone").is_none_or(|min| !initial && zone >= min as i64)
            })
            .filter_map(|buff| buff.num("delta"))
            .map(|n| n as i64)
            .sum()
    }
    fn add_recruit(&mut self, rarity: &str, min_zone: Option<f64>, value: i64) {
        let mut buff = RelicBuff::scalar("recruit_cost", "delta", value as f64);
        buff.entries
            .push(("rarity".into(), None, Some(rarity.into())));
        if let Some(min) = min_zone {
            buff.entries.push(("min_zone".into(), Some(min), None));
        }
        self.rows.push(Phase::Recruit.name(), buff);
    }
    fn add(&mut self, key: &str, value: i64) {
        // The source text specifies rarity and, for some rows, a floor or non-initial restriction.
        let recruit = match key {
            "hope.3up" => Some(("TIER_3,TIER_4,TIER_5,TIER_6", None)),
            "hope.4up" => Some(("TIER_4,TIER_5,TIER_6", None)),
            "hope.5" => Some(("TIER_5", None)),
            "hope.6" => Some(("TIER_6", None)),
            "hope.noninitial5" => Some(("TIER_5", Some(1.0))),
            "hope.noninitial6" => Some(("TIER_6", Some(1.0))),
            _ => None,
        };
        if let Some((rarity, min_zone)) = recruit {
            self.add_recruit(rarity, min_zone, value);
            return;
        }
        let spec = binding(key);
        let mut buff = RelicBuff::scalar(spec.key, spec.param, spec.encode(value));
        if key == "sanity" {
            buff.entries
                .push(("id".into(), None, Some("rogue_2_san".into())));
        }
        self.rows.push(spec.phase.name(), buff);
    }
    fn read(&mut self, text: &str, key: &'static str, before: &str, after: &str) {
        if let Some(n) = number_after(text, before, after) {
            self.add(key, n);
        }
    }
}

/// Numbered main floors are package topology, not difficulty thresholds.
pub(super) fn last_main_floor(pkg: &Package, theme: &str) -> i64 {
    struct Floors(BTreeMap<String, i64>);
    let list = pkg.cached_projection(|| {
        Floors(
            pkg.rogue_root()
                .into_iter()
                .flat_map(|root| key_values(root.list("Details")))
                .map(|(theme, detail)| {
                    let count = detail.list("Zones").map_or(0, |zones| {
                        (1..=zones.len())
                            .take_while(|i| {
                                detail.dict_record("Zones", &format!("zone_{i}")).is_some()
                            })
                            .count() as i64
                    });
                    (theme.to_owned(), count)
                })
                .collect(),
        )
    });
    list.0.get(theme).copied().unwrap_or(0)
}

fn ordinal(text: &str) -> Option<i64> {
    let text = text.trim_start_matches('第');
    if let Ok(value) = text.parse::<i64>() {
        return (value > 0).then_some(value);
    }
    let digit = |s: &str| {
        ["一", "二", "三", "四", "五", "六", "七", "八", "九"]
            .iter()
            .position(|&d| d == s)
            .map(|x| 1 + x as i64)
    };
    if let Some((a, b)) = text.split_once('十') {
        Some(
            if a.is_empty() { 1 } else { digit(a)? } * 10
                + if b.is_empty() { 0 } else { digit(b)? },
        )
    } else {
        digit(text)
    }
}

pub(super) fn number_after(text: &str, before: &str, after: &str) -> Option<i64> {
    let start = text.split_once(before)?.1.trim_start();
    let digits = start.strip_prefix(['+', '-']).unwrap_or(start);
    let count = digits.bytes().take_while(u8::is_ascii_digit).count();
    if count == 0 || !digits[count..].starts_with(after) {
        return None;
    }
    start[..start.len() - digits.len() + count].parse().ok()
}

/// Read a decimal from an exact native rule fragment. A complete qualifier,
/// including the unit, keeps unrelated numbers in the same sentence out.
pub(super) fn decimal_after(text: &str, before: &str, unit: &str) -> Option<f64> {
    let rest = text.split_once(before)?.1.trim_start();
    let digits = rest.strip_prefix(['+', '-']).unwrap_or(rest);
    let count = digits.bytes().take_while(|byte| byte.is_ascii_digit() || *byte == b'.').count();
    if count == 0 || !digits[count..].starts_with(unit) { return None; }
    rest[..rest.len() - digits.len() + count].parse::<f64>().ok().filter(|n| n.is_finite())
}

pub(super) fn module_row<'a>(
    pkg: &'a Package, theme: &str, module: &str, table: &str, id: &str,
) -> Option<Record<'a>> {
    pkg.rogue_module(theme)?.table(module)?.dict_record(table,id)
}

struct Index(BTreeMap<String, BTreeMap<(i64, i64), Arc<Effects>>>);

fn difficulties(data: Record<'_>) -> BTreeMap<(i64, i64), Record<'_>> {
    super::common::difficulty_rows(data).collect()
}

pub(super) fn at(pkg: &Package, theme: &str, mode: &str, grade: i64) -> Arc<Effects> {
    if !matches!(
        mode,
        "EASY" | "NORMAL" | "HARD" | "MONTH_TEAM" | "CHALLENGE"
    ) {
        return Arc::default();
    }
    let mode_id = super::mode_id(mode);
    let all = pkg.cached_projection(|| {
        let mut map = BTreeMap::new();
        if let Some(root) = pkg.rogue_root() {
            for (theme, detail) in key_values(root.list("Details")) {
                let customized = customize_data(&root, theme).map(difficulties).unwrap_or_default();
                let modules = pkg.rogue_module(theme);
                let phase_levels = |module: &str, field: &str| -> BTreeMap<String, Option<i64>> {
                    let mut levels = BTreeMap::new();
                    if let Some(data) = modules.and_then(|m| m.table(module)) {
                        for (_, row) in key_values(data.list(field)) {
                            if let (Some(name), Some(level)) =
                                (row.str("LevelName"), row.i64("Level"))
                            {
                                levels
                                    .entry(name.to_owned())
                                    .and_modify(|v| {
                                        if *v != Some(level) {
                                            *v = None;
                                        }
                                    })
                                    .or_insert(Some(level));
                            }
                        }
                    }
                    levels
                };
                let weather = phase_levels("Weather", "MainWeatherData");
                let disaster = phase_levels("Disaster", "DisasterData");
                let wrath = phase_levels("Wrath", "WrathData");
                let mut modes = BTreeMap::new();
                let mut prev = None;
                let mut running = Effects::default();
                for ((m, g), row) in difficulties(detail) {
                    if prev != Some(m) {
                        running = Effects::default();
                        prev = Some(m);
                    }
                    let text = row
                        .str("RuleDesc")
                        .unwrap_or_default()
                        .trim()
                        .replace('％', "%");
                    // Grade zero describes its own environment, not an extra modifier on higher grades.
                    let mut current = if g == 0 {
                        let mut exact = Effects::default();
                        interpret(pkg, theme, &text, &detail, &mut exact);
                        exact
                    } else {
                        interpret(pkg, theme, &text, &detail, &mut running);
                        for replacement in row.records("RuleDescReplacements") {
                            if replacement
                                .str("RuleDesc")
                                .is_some_and(|s| s.contains("有概率出现不同的险路恶敌战斗"))
                            {
                                if let Some(start) = replacement.str("EnrollId").and_then(|id| {
                                    detail.dict_record("Enrolls", id)?.i64("EnrollTime")
                                }) {
                                    running.rows.replace(
                                        "map",
                                        RelicBuff::scalar("alternate.boss", "since", start as f64),
                                    );
                                }
                            }
                        }
                        running.clone()
                    };
                    current.indexed = true;
                    let summary = row.str("AddDesc").unwrap_or_default().replace('％', "%");
                    if summary.starts_with("每进入") {
                        let both = number_after(&summary, "所有敌人攻击力和生命值额外", "%");
                        let atk =
                            both.or_else(|| number_after(&summary, "所有敌人攻击力额外", "%"));
                        let hp = both.or_else(|| number_after(&summary, "，生命值额外", "%"));
                        if let (Some(atk), Some(hp)) = (atk, hp) {
                            current.add("floor.atk", atk);
                            current.add("floor.hp", hp);
                        }
                    }
                    if let Some(custom) = customized.get(&(m, g)) {
                        if let Some(rate) = custom.f32("TotemProb") {
                            current.rows.replace(
                                "totem",
                                RelicBuff::scalar("totem.affix", "rate", f64::from(rate) / 100.0),
                            );
                        }
                        for (value, field, key) in [
                            (&weather, "LeftWeatherDesc", "weather.phase"),
                            (&disaster, "LeftDisasterDesc", "era.phase"),
                            (&wrath, "LeftWrathDesc", "wrath.phase"),
                        ] {
                            if let Some(phase) = custom
                                .str(field)
                                .and_then(|name| value.get(name))
                                .copied()
                                .flatten()
                            {
                                current.add(key, phase);
                            }
                        }
                        if let Some(level) = custom.nonempty_str("GildProbDisplay") {
                            current.rows.replace(
                                "copper",
                                RelicBuff::label("gild.probability", "level", level),
                            );
                        }
                    }
                    modes.insert((m, g), Arc::new(current));
                }
                map.insert(theme.to_owned(), modes);
            }
        }
        Index(map)
    });
    all.0
        .get(theme)
        .and_then(|rows| rows.get(&(mode_id, grade)))
        .cloned()
        .unwrap_or_default()
}

pub(super) fn current(pkg: &Package, run: &Value) -> Arc<Effects> {
    let game = &run["game"];
    match (
        game["theme"].as_str(),
        game["mode"].as_str(),
        game["modeGrade"].as_i64(),
    ) {
        (Some(t), Some(m), Some(g)) => at(pkg, t, m, g),
        _ => Arc::default(),
    }
}

fn interpret_floor_reward(detail: &Record<'_>, theme: &str, text: &str, effects: &mut Effects) {
    let Some((region, reward)) = text.strip_prefix("进入")
        .and_then(|line| line.split_once("时，随机获得")) else { return };
    let name = region.strip_prefix('【').and_then(|line| line.strip_suffix('】')).unwrap_or(region);
    let pools: &[&str] = match (theme, reward) {
        ("rogue_1", "一份剧作家手稿") => &["playwright_manuscript"],
        ("rogue_1", "一个负面效果收藏品和一个特殊的正面效果收藏品") => {
            &["negative_relic", "special_positive_relic"]
        }
        ("rogue_4", "一个遭诅古物") => &["curse_relic"],
        _ => return,
    };
    let mut zones = key_values(detail.list("Zones"))
        .filter(|(id, row)| row.str("Name") == Some(name)
            && id.strip_prefix("zone_").is_some_and(|index| index.parse::<i64>().is_ok()));
    let Some((zone, _)) = zones.next().filter(|_| zones.next().is_none()) else { return };
    for &pool in pools {
        let mut buff = RelicBuff::scalar("zone_into_reward_pool", "count", 1.0);
        buff.entries.push(("zone".into(), None, Some(zone.to_owned())));
        buff.entries.push(("pool".into(), None, Some(pool.to_owned())));
        effects.rows.push(Phase::EnterFloor.name(), buff);
    }
}

// Match mechanics by their wording because editions can move or repeat a rule at any grade.
fn interpret(pkg: &Package, theme: &str, text: &str, detail: &Record<'_>, effects: &mut Effects) {
    shared::opening_relic(detail, text, effects);
    effects.read(text, "deploy", "可同时部署人数", "");
    // The selected Init row already includes InitialHp and InitialMaxHp changes.
    shared::recruit_cost(detail, text, effects);
    if text.contains("登场后") && text.contains("秒内受到物理和法术伤害") {
        effects.read(text, "spawn.duration", "登场后", "秒");
        effects.read(text, "spawn.resist", "秒内受到物理和法术伤害", "%");
        effects.read(text, "spawn.atk", "攻击力", "%");
    }
    interpret_floor_reward(detail, theme, text, effects);
    match theme {
        "rogue_1" => themes::rogue_1(text, effects),
        "rogue_2" => themes::rogue_2(detail, text, effects),
        "rogue_3" => themes::rogue_3(detail, text, effects),
        "rogue_4" => themes::rogue_4(text, effects),
        "rogue_5" => themes::rogue_5(text, effects),
        "rogue_6" => themes::rogue_6(pkg, detail, text, effects),
        _ => {}
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConditionalRune {
    theme: String,
    gate: String,
    stage: Option<String>,
    buff: RelicBuff,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CurseSlot {
    pub(super) id: String,
    pub(super) weight: u32,
    pub(super) enroll: Option<String>,
}

pub(in crate::rlv2) struct LocalTables {
    runes: Vec<ConditionalRune>,
    curses: Vec<CurseSlot>,
}

pub(super) fn parse_tables(runes: &Value, curses: &Value) -> RuleResult<LocalTables> {
    let runes: Vec<ConditionalRune> = serde_json::from_value(runes.clone()).map_err(|e| {
        RuleError::internal(format!("data/rlv2.json 的 localDifficultyRunes 无效：{e}"))
    })?;
    for row in &runes {
        if !matches!(
            row.theme.as_str(),
            "rogue_1" | "rogue_2" | "rogue_3" | "rogue_4" | "rogue_5" | "rogue_6"
        ) || row.gate.is_empty()
            || row.stage.as_ref().is_some_and(String::is_empty)
        {
            return Err(RuleError::internal(
                "data/rlv2.json 的条件难度 Buff 缺少有效主题、条件或关卡名",
            ));
        }
    }
    let curses: Vec<CurseSlot> = serde_json::from_value(curses.clone()).map_err(|e| {
        RuleError::internal(format!(
            "data/rlv2.json 的 rogue_2.localDifficultyCursePool 无效：{e}"
        ))
    })?;
    let mut ids = std::collections::HashSet::new();
    if curses.iter().any(|row| {
        row.id.is_empty()
            || row.weight == 0
            || !ids.insert(&row.id)
            || row.enroll.as_ref().is_some_and(String::is_empty)
    }) {
        return Err(RuleError::internal(
            "data/rlv2.json 的遭诅古物池包含重复物品、空键或非正权重",
        ));
    }
    Ok(LocalTables { runes, curses })
}


pub(super) fn curse_pool(pkg: &Package) -> RuleResult<&[CurseSlot]> {
    Ok(&super::catalog::loaded(pkg)?.difficulty.curses)
}

pub(super) fn custom_runes(
    pkg: &Package,
    theme: &str,
    effects: &Effects,
    stage: &str,
    runes: &mut super::runes::Runes,
) -> RuleResult {
    if !pkg.allows_custom_rlv2_rules() {
        return Ok(());
    }
    let tables = &super::catalog::loaded(pkg)?.difficulty;
    for row in &tables.runes {
        if row.theme == theme
            && effects.enabled(&row.gate)
            && row
                .stage
                .as_deref()
                .is_none_or(|required| required == stage)
        {
            runes.entries.push(row.buff.clone().into_rune());
        }
    }
    Ok(())
}

pub(super) fn mutations(pkg: &Package, game: &Value, detail: &Record<'_>) -> Vec<String> {
    let rows: Vec<_> = key_values(detail.list("CharBuffData"))
        .filter(|(_, row)| {
            row.enum_name("BuffType", "enum__Torappu_RoguelikeGameCharBuffType") == Some("MUTATION")
        })
        .collect();
    let base = |id: &str, row: &Record<'_>| {
        row.str("IconId").and_then(|icon| icon.strip_prefix("pic_")) == Some(id)
    };
    let simple_names: Vec<_> = rows
        .iter()
        .filter(|(id, row)| base(id, row))
        .filter_map(|(_, row)| row.nonempty_str("OuterName"))
        .collect();
    let prescribed: Vec<_> = game["game"]["mode"]
        .as_str()
        .filter(|mode| *mode == "CHALLENGE")
        .and_then(|_| detail.dict_record("Challenges", game["game"]["predefined"].as_str()?))
        .into_iter()
        .flat_map(|r| dtnext_data::record::strings(r.list("ChallengeConditionDes")))
        .filter_map(|line| line.split_once("加剧：").map(|(name, _)| name))
        .collect();
    let combined = current(pkg, game).enabled("mutation.combined");
    rows.into_iter()
        .filter(|(id, row)| {
            let Some(name) = row.nonempty_str("OuterName") else {
                return false;
            };
            if !prescribed.is_empty() {
                return name
                    .strip_suffix('+')
                    .is_some_and(|stem| prescribed.contains(&stem));
            }
            if combined {
                return name.split_once('与').is_some_and(|(left, right)| {
                    left != right
                        && [left, right].into_iter().all(|part| {
                            !part.is_empty()
                                && simple_names
                                    .iter()
                                    .filter(|base| base.ends_with(part))
                                    .count()
                                    == 1
                        })
                });
            }
            base(id, row)
        })
        .map(|(id, _)| id.to_owned())
        .collect()
}
