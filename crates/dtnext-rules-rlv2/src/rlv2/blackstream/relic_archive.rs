//! 黑流树海收藏品编目。资格只限制抽取候选，不决定收藏品的来源或难度形态。
use dtnext_data::record::key_values;
use super::progress::{self, EndingClear};
use super::super::{RLV2_DETAILS, RLV2_TABLE, scrap};
use crate::RuleError;
use crate::ext::{ext_get, ext_set, ext_set_i64};
use dtnext_data::{Package, Record};
use dtnext_state::{ObjectRow, PlayerState};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

const THEME: &str = "rogue_6";
const EXPANSION: &str = "rogue_6_enroll_1";
const OUTER: &[&str] = &["rlv2", "outer", THEME];
const RELICS: &[&str] = &["rlv2", "outer", THEME, "collect", "relic"];
const TOTALS: &[&str] = &["rlv2", "progress", THEME, "relicArchive"];
const SEEN: &[&str] = &["rlv2", "run", "relicsSeen"];
const LOCKED: i64 = 0;
const UNATTAINED: i64 = 1;
const ATTAINED: i64 = 2;

fn enroll_time(detail: Record<'_>, id: &str) -> Option<i64> {
    scrap::row(&detail, "Enrolls", id)?.i64("EnrollTime")
}

struct RelicRule {
    id: String,
    start: i64,
    unconditional: bool,
}

pub(super) struct Archive<'a> {
    pkg: &'a Package,
    detail: Record<'a>,
    entries: Record<'a>,
}

// 同步和开局可直接借用槽树；结算必须读取尚未提交的局末候选态。
enum Relics<'a> {
    Saved(Option<ObjectRow<'a>>),
    Candidate { entries: &'a Value, seen: &'a Value },
}

impl Relics<'_> {
    fn is_object(&self) -> bool {
        match self {
            Self::Saved(row) => row.as_ref().is_some_and(ObjectRow::is_object),
            Self::Candidate { entries, .. } => entries.is_object(),
        }
    }

    fn copy_entries(&self) -> Map<String, Value> {
        match self {
            Self::Saved(Some(row)) => match row.to_value() {
                Value::Object(entries) => entries,
                _ => Map::new(),
            },
            Self::Saved(None) => Map::new(),
            Self::Candidate { entries, .. } => entries.as_object().cloned().unwrap_or_default(),
        }
    }
}

impl<'a> Archive<'a> {
    pub(super) fn load(pkg: &'a Package, now: i64) -> Option<Self> {
        let start = pkg.record(RLV2_TABLE, "Topics", THEME)?.i64("StartTime")?;
        if now < start {
            return None;
        }
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)?;
        let entries = detail.table("ArchiveComp")?.table("Relic")?;
        Some(Self { pkg, detail, entries })
    }

    fn start(&self, entry: Record<'a>) -> Option<i64> {
        match entry.str("EnrollId").filter(|id| !id.is_empty()) {
            Some(id) => enroll_time(self.detail, id),
            None => Some(i64::MIN),
        }
    }

    fn rules(&self) -> std::sync::Arc<Vec<RelicRule>> {
        self.pkg.cached_projection(|| {
            let items: BTreeMap<_, _> = key_values(self.detail.list("Items")).collect();
            key_values(self.entries.list("Relic")).filter_map(|(id, entry)| {
                Some(RelicRule {
                    id: id.to_owned(),
                    start: self.start(entry)?,
                    unconditional: items.get(id).is_some_and(|item| {
                        item.str("UnlockCondDesc").is_none_or(|desc| desc.trim().is_empty())
                    }),
                })
            }).collect()
        })
    }

    fn variants(&self) -> impl Iterator<Item = (&'a str, &'a str)> + '_ {
        key_values(self.detail.list("DifficultyUpgradeRelicGroups")).flat_map(|(_, group)| {
            let members = group.records("RelicData");
            let base = group.records("RelicData")
                .find(|row| row.i64("EquivalentGrade").unwrap_or(0) == 0)
                .and_then(|row| row.str("RelicId"));
            members.filter_map(move |row| {
                let id = row.str("RelicId")?;
                base.filter(|base| *base != id).map(|base| (id, base))
            })
        })
    }

    fn can_record(&self, game: &Value) -> bool {
        game["theme"].as_str() == Some(THEME)
            && game["mode"].as_str() == Some("NORMAL")
            && self.detail.records("Difficulties").any(|row| {
                row.i64("ModeDifficulty") == Some(super::super::mode_id("NORMAL"))
                    && Some(row.i64("Grade").unwrap_or(0)) == game["modeGrade"].as_i64()
                    && row.bool("CanUnlockItem") == Some(true)
            })
    }

    pub(super) fn sync_outer(
        &self, state: &mut PlayerState, outer: &Value, endings: &BTreeMap<String, EndingClear>, now: i64,
    ) -> Result<(), RuleError> {
        let totals = Totals::read(state);
        let facts = Facts::from_saved(self, outer, &totals, endings, now);
        let previous = Relics::Saved(state.object_row(RELICS));
        if let Some(projection) = self.project(&facts, previous, now, None) {
            state.set_value(RELICS, Value::Object(projection))?;
        }
        Ok(())
    }

    fn project(
        &self,
        facts: &Facts<'_>,
        previous: Relics<'_>,
        now: i64,
        mut open: Option<&mut BTreeSet<String>>,
    ) -> Option<Map<String, Value>> {
        let mut projection = (!previous.is_object()).then(Map::new);
        for rule in self.rules().iter() {
            if now < rule.start {
                continue;
            }
            let id = rule.id.as_str();
            let saved;
            let (old, attained) = match &previous {
                Relics::Candidate { entries, seen } => (&entries[id], count(seen, id) > 0),
                Relics::Saved(rows) => {
                    let row = rows.as_ref().and_then(|rows| rows.member(id));
                    if matches!(row.as_ref().and_then(|r| r.get_i64("state")), Some(UNATTAINED | ATTAINED)) {
                        if let Some(open) = open.as_deref_mut() {
                            open.insert(id.to_owned());
                        }
                        continue;
                    }
                    saved = row.map(|row| row.to_value()).unwrap_or_default();
                    (&saved, false)
                }
            };
            let status = old["state"].as_i64().unwrap_or(LOCKED);
            let next = if attained && status != ATTAINED {
                Some(json!({"state": ATTAINED, "progress": null}))
            } else if matches!(status, UNATTAINED | ATTAINED) {
                None
            } else if rule.unconditional {
                Some(json!({"state": UNATTAINED, "progress": null}))
            } else if let Some((value, target)) = facts.condition(id) {
                let value = value.max(count(&old["progress"], 0)).min(target);
                Some(if value == target {
                    json!({"state": UNATTAINED, "progress": null})
                } else {
                    json!({"state": LOCKED, "progress": [value, target]})
                })
            } else if status == LOCKED && old["progress"].is_array() {
                None
            } else {
                Some(json!({"state": LOCKED, "progress": [0, 1]}))
            };
            if let Some(open) = open.as_deref_mut() {
                if next.as_ref().unwrap_or(old)["state"].as_i64().is_some_and(|s| s >= UNATTAINED) {
                    open.insert(id.to_owned());
                }
            } else if let Some(next) = next.filter(|next| next != old) {
                // 首个变更才复制原编目，保留未知条目和尚未开放的记录。
                projection.get_or_insert_with(|| previous.copy_entries())
                    .insert(id.to_owned(), next);
            }
        }
        projection
    }
}

/// 国服 2.7.91 只提供 UnlockCondDesc，没有可执行的 Collect 表。
/// 规则以编目 id 绑定；隐藏的结局条件以 PRTS「拟造物质编目」No.122/135/202/203/243 为准。
struct Facts<'a> {
    outer: &'a Value,
    totals: &'a Totals,
    endings: &'a BTreeMap<String, EndingClear>,
    clear_after_expansion: bool,
}

impl<'a> Facts<'a> {
    fn from_saved(
        archive: &Archive<'_>,
        outer: &'a Value,
        totals: &'a Totals,
        endings: &'a BTreeMap<String, EndingClear>,
        now: i64,
    ) -> Self {
        Self {
            outer,
            totals,
            endings,
            clear_after_expansion: enroll_time(archive.detail, EXPANSION).is_some_and(|time| {
                now >= time && progress::completed_since(endings, time)
            }),
        }
    }

    fn condition(&self, id: &str) -> Option<(i64, i64)> {
        let once = |met: bool| (i64::from(met), 1);
        let clears = |target| {
            let count = self
                .endings
                .values()
                .map(|row| row.count)
                .fold(0, i64::saturating_add);
            (count, target)
        };
        let ending = |ending: &str| once(self.endings.contains_key(ending));
        let band = |id: &str| once(sum_counts(&self.outer["record"]["bandCnt"][id]) > 0);
        let kills = |enemy: &str| (self.totals.boss_kills.get(enemy).copied().unwrap_or(0), 2);
        let profession = |id: &str| once(self.totals.professions.contains(id));
        let wins = |target| (sum_counts(&self.outer["record"]["stageCnt"]), target);
        let t = self.totals;
        Some(match id.strip_prefix("rogue_6_relic_")? {
            "legacy_4" => kills("enemy_2143_shwksc"),
            "legacy_11" | "cargo_5" | "cargo_6" => ending("ro6_ending_2"),
            "legacy_14" => band("rogue_6_band_13"),
            "legacy_17" => band("rogue_6_band_8"),
            "legacy_20" => band("rogue_6_band_12"),
            "legacy_21" => (t.recruits, 70),
            "legacy_36" | "legacy_37" => (t.zone3_qualified, 3),
            "legacy_41" => once(t.clear_with_hope),
            "legacy_43" => (t.hope_gained, 50),
            "legacy_44" => (t.hope_gained, 150),
            "legacy_48" => (t.hp_lost, 50),
            "legacy_49" | "legacy_116" => (t.hp_lost, 125),
            "legacy_50" => band("rogue_6_band_21"),
            "legacy_52" => clears(8),
            "legacy_55" => profession("SUPPORT"),
            "legacy_56" => band("rogue_6_band_11"),
            "legacy_59" => once(t.clear_with_gold),
            "legacy_60" => (count(&self.outer["bank"], "record"), 250),
            "legacy_62" => once(t.low_loss_wins.contains("ro6_t_1")),
            "legacy_63" => once(t.clear_with_deployments),
            "legacy_82" | "legacy_90" => clears(6),
            "legacy_93" => clears(3),
            "legacy_94" => once(t.battle_hp_lost_max >= 8),
            "legacy_97" => kills("enemy_2140_shsgzd"),
            "legacy_99" => {
                once(t.low_loss_wins.contains("ro6_t_4") || t.low_loss_wins.contains("ro6_e_t_4"))
            }
            "legacy_101" => band("rogue_6_band_9"),
            "legacy_104" | "fight_20" => clears(5),
            "legacy_110" => once(t.passed_zone1),
            "legacy_113" => (t.relics_gained, 100),
            "legacy_119" | "legacy_120" | "legacy_121" => clears(7),
            "legacy_122" => profession("SNIPER"),
            "legacy_123" => profession("WARRIOR"),
            "legacy_125" => wins(20),
            "legacy_126" => wins(40),
            "legacy_127" => wins(60),
            "legacy_133" => once(t.max_capacity >= 13),
            "legacy_137" | "legacy_138" | "legacy_139" | "legacy_140" => clears(9),
            "fight_3" | "fight_4" | "fight_5" | "fight_6" => clears(1),
            "fight_9" => kills("enemy_2138_shdbjg"),
            "fight_10" => ending("ro6_ending_3"),
            "fight_12" => clears(2),
            "fight_16" | "fight_17" => clears(4),
            "fight_23" => ending("ro6_ending_1"),
            "fight_24" => profession("TANK"),
            "hand_7" => band("rogue_6_band_10"),
            "artifact_1" | "artifact_6" => clears(10),
            "final_1" | "final_2" | "final_3" | "final_4" | "final_5" | "final_6" => clears(1),
            "final_7" | "final_8" | "final_9" | "final_10" => once(self.clear_after_expansion),
            _ => return None,
        })
    }
}

fn count(value: &Value, key: impl serde_json::value::Index) -> i64 {
    value.get(key).and_then(Value::as_i64).unwrap_or(0).max(0)
}

fn sum_counts(value: &Value) -> i64 {
    value
        .as_object()
        .into_iter()
        .flat_map(|map| map.values())
        .filter_map(Value::as_i64)
        .filter(|n| *n > 0)
        .fold(0, i64::saturating_add)
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Totals {
    recruits: i64,
    hope_gained: i64,
    hp_lost: i64,
    relics_gained: i64,
    zone3_qualified: i64,
    battle_hp_lost_max: i64,
    max_capacity: i64,
    boss_kills: BTreeMap<String, i64>,
    professions: BTreeSet<String>,
    low_loss_wins: BTreeSet<String>,
    passed_zone1: bool,
    clear_with_hope: bool,
    clear_with_gold: bool,
    clear_with_deployments: bool,
}

impl Totals {
    fn read(state: &mut PlayerState) -> Self {
        ext_get(state, TOTALS)
            .and_then(|data| serde_json::from_value(data).ok())
            .unwrap_or_default()
    }

    fn add_run(
        &mut self,
        run: &Value,
        current: &Value,
        brief: &Value,
        record: &Value,
        success: bool,
    ) {
        self.recruits = self
            .recruits
            .saturating_add(count(record, "cntRecruitChar"));
        self.hope_gained = self.hope_gained.saturating_add(count(run, "hopeGained"));
        self.hp_lost = self.hp_lost.saturating_add(count(run, "battleHpLost"));
        let seen = run["relicsSeen"]
            .as_object()
            .into_iter()
            .flat_map(|map| map.values())
            .filter(|value| value.as_i64().is_some_and(|n| n > 0))
            .count() as i64;
        self.relics_gained = self
            .relics_gained
            .saturating_add(count(run, "gainedRelics").max(seen));
        self.zone3_qualified = self
            .zone3_qualified
            .saturating_add(i64::from(count(run, "zone3Qualified") > 0));
        self.battle_hp_lost_max = self.battle_hp_lost_max.max(count(run, "battleHpLostMax"));
        self.max_capacity = self
            .max_capacity
            .max(count(run, "maxCapacity"))
            .max(count(&current["player"]["property"], "capacity"));
        for enemy in [
            "enemy_2143_shwksc",
            "enemy_2140_shsgzd",
            "enemy_2138_shdbjg",
        ] {
            let kills = count(&run["enemyKills"], enemy);
            if kills > 0 {
                let total = self.boss_kills.entry(enemy.to_owned()).or_default();
                *total = total.saturating_add(kills);
            }
        }
        for id in ["SUPPORT", "SNIPER", "WARRIOR", "TANK"] {
            if count(&run["battleProfessionMax"], id) >= 3 {
                self.professions.insert(id.to_owned());
            }
        }
        for id in ["ro6_t_1", "ro6_t_4", "ro6_e_t_4"] {
            if count(&run["lowLossWins"], id) > 0 {
                self.low_loss_wins.insert(id.to_owned());
            }
        }
        self.passed_zone1 |= count(&run["training"]["zones"], "zone_1") > 0
            || current["map"]["zones"].as_object().is_some_and(|zones| {
                zones
                    .values()
                    .any(|zone| zone["id"].as_str() == Some("zone_2"))
            });
        if success {
            self.clear_with_hope |= count(&brief["endProperty"], "populationMax") >= 60;
            self.clear_with_gold |= count(&brief["endProperty"], "gold") >= 30;
            self.clear_with_deployments |= count(run, "deployments") >= 80;
        }
    }
}

/// 只刷新编目，不重置已经开放或获得的条目。
pub(in crate::rlv2) fn sync(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    let Some(archive) = Archive::load(pkg, now) else {
        return Ok(());
    };
    if state.object_len(OUTER).is_none() {
        let Some(init) = super::super::find_init_row(&archive.detail, "NORMAL", 0, None) else {
            return Ok(());
        };
        super::super::ensure_outer_theme(state, pkg, THEME, &archive.detail, &init)?;
    }
    let outer = progress::saved_records(state);
    let endings = progress::ending_clears(state, &outer, "NORMAL");
    archive.sync_outer(state, &outer, &endings, now)
}

/// 开局固化；返回基础 id 及共享资格的形态 id，不写档，也不挑选难度形态。
pub(in crate::rlv2) fn unlock_snapshot(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> BTreeSet<String> {
    let Some(archive) = Archive::load(pkg, now) else {
        return BTreeSet::new();
    };
    let outer = progress::saved_records(state);
    let totals = Totals::read(state);
    let endings = progress::ending_clears(state, &outer, "NORMAL");
    let facts = Facts::from_saved(&archive, &outer, &totals, &endings, now);
    let mut open = BTreeSet::new();
    let previous = Relics::Saved(state.object_row(RELICS));
    archive.project(&facts, previous, now, Some(&mut open));
    for (id, base) in archive.variants() {
        if open.contains(base) {
            open.insert(id.to_owned());
        }
    }
    open
}

/// 真实入手时登记基础 id 和即时图鉴状态；不改变开局抽取快照，不计入手次数。
pub(in crate::rlv2) fn mark_attained(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    id: &str,
    now: i64,
) -> Result<(), RuleError> {
    let Some(archive) = Archive::load(pkg, now) else {
        return Ok(());
    };
    if !archive.can_record(&current["game"]) {
        return Ok(());
    }
    let base = archive
        .variants()
        .find(|(variant, _)| *variant == id)
        .map_or(id, |(_, base)| base);
    let Some(entry) = scrap::row(&archive.entries, "Relic", base) else {
        return Ok(());
    };
    if archive.start(entry).is_none_or(|start| now < start) {
        return Ok(());
    }
    ext_set_i64(state, &[SEEN, &[base]].concat(), 1)?;
    let entry_path = &[RELICS, &[base]].concat();
    if !state
        .get(entry_path)
        .is_some_and(|entry| entry["state"].as_i64() == Some(ATTAINED))
    {
        state.set_value(entry_path, json!({"state": ATTAINED, "progress": null}))?;
    }
    Ok(())
}

/// 在局末候选态且仍有 GAME_SETTLE 时调用一次；须晚于同局 stageCnt/bandCnt 和投资记录入账。
pub(crate) fn settle(
    state: &mut PlayerState,
    pkg: &Package,
    outer: &mut Value,
    current: &Value,
    brief: &Value,
    record: &Value,
    success: bool,
    now: i64,
) -> Result<(), RuleError> {
    let Some(archive) = Archive::load(pkg, now) else {
        return Ok(());
    };
    if !archive.can_record(&current["game"]) {
        return Ok(());
    }
    let run = ext_get(state, &["rlv2", "run"]).unwrap_or(Value::Null);
    let mut totals = Totals::read(state);
    totals.add_run(&run, current, brief, record, success);
    let endings = progress::ending_clears(state, outer, "NORMAL");
    // 局末 outer 是候选态，扩展开放后的通关资格仍取已提交的记录。
    let facts = Facts {
        outer,
        totals: &totals,
        endings: &endings,
        clear_after_expansion: enroll_time(archive.detail, EXPANSION).is_some_and(|time| {
            now >= time && progress::has_clear_since(state, time)
        }),
    };
    let previous = Relics::Candidate { entries: &outer["collect"]["relic"], seen: &run["relicsSeen"] };
    let projection = archive.project(&facts, previous, now, None);
    ext_set(state, TOTALS, json!(totals))?;
    if let Some(projection) = projection {
        outer["collect"]["relic"] = Value::Object(projection);
    }
    Ok(())
}

pub(in crate::rlv2) fn record_floor_clear(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    zone: i64,
) {
    if zone != 1002 {
        return;
    }
    let mut positions = [0; 2];
    for (_, ch) in current["troop"]["chars"].as_object().into_iter().flatten() {
        if ch["type"].as_str() == Some(super::super::mercenary::STATE) {
            continue;
        }
        let position = ch["charId"]
            .as_str()
            .and_then(|id| {
                pkg.record(
                    dtnext_rules_core::character::CHARACTER_TABLE,
                    dtnext_rules_core::character::CHARS_CONTAINER,
                    id,
                )
            })
            .and_then(|row| row.i64("Position"));
        match position {
            Some(1) => positions[0] += 1,
            Some(2) => positions[1] += 1,
            _ => {}
        }
    }
    if positions.into_iter().any(|n| n >= 6) {
        super::super::run_counter_add(state, &["zone3Qualified"], 1);
    }
}

pub(in crate::rlv2) fn record_battle(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    snapshot: &Value,
    stage: &str,
    victory: bool,
    hp_lost: Option<i64>,
) -> Result<(), RuleError> {
    if let Some(loss) = hp_lost {
        super::super::run_counter_add(state, &["battleHpLost"], loss);
        record_max(state, "battleHpLostMax", loss)?;
        if victory && loss <= 3 && matches!(stage, "ro6_t_1" | "ro6_t_4" | "ro6_e_t_4") {
            super::super::run_counter_add(state, &["lowLossWins", stage], 1);
        }
    }
    if victory {
        let mut counts = BTreeMap::<String, i64>::new();
        for inst in snapshot["relicSquad"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let profession = current["troop"]["chars"][inst]["charId"]
                .as_str()
                .and_then(|id| {
                    pkg.record(
                        dtnext_rules_core::character::CHARACTER_TABLE,
                        dtnext_rules_core::character::CHARS_CONTAINER,
                        id,
                    )
                })
                .and_then(|record| record.i64("Profession"))
                .and_then(|role| pkg.enum_name("enum__Torappu_ProfessionCategory", role));
            if let Some(profession) = profession {
                *counts.entry(profession.to_owned()).or_default() += 1;
            }
        }
        for (role, value) in counts {
            let path = ["rlv2", "run", "battleProfessionMax", &role];
            let old = crate::ext::ext_get_i64(state, &path).unwrap_or(0);
            if value > old {
                ext_set_i64(state, &path, value)?;
            }
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn record_max(state: &mut PlayerState, key: &str, amount: i64) -> Result<(), RuleError> {
    let path = ["rlv2", "run", key];
    if amount > crate::ext::ext_get_i64(state, &path).unwrap_or(0) {
        ext_set_i64(state, &path, amount)?;
    }
    Ok(())
}
