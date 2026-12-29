use crate::*;
use crate::battle::policy::{BattleRules, report::{ReportContext, ThemeFacts}};
use dtnext_rules_core::battle_stats;
use dtnext_rules_core::prelude::*;
use std::collections::BTreeMap;

/// Facts from the client report, before applying any theme-specific losses,
/// rewards, or victory rules.
#[derive(Debug, Clone)]
pub struct BattleFacts {
    pub complete_state: i64,
    pub kill_cnt: i64,
    pub leaked_enemies: i64,
    pub(crate) enemy_exits: BTreeMap<String, i64>,
    pub interrupt: bool,
    pub give_up: bool,
    pub deployments: BTreeMap<String, i64>,
    pub skill_triggers: BTreeMap<String, i64>,
    pub enemy_kills: BTreeMap<String, i64>,
    pub radian_kill_event: i64,
    pub hp_left: Option<i64>,
    pub(crate) total_heal_milli: Option<i64>,
    pub(crate) duel: DuelFacts,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DuelFacts {
    result: i64,
    pub(crate) group: i64,
}

impl DuelFacts {
    pub(crate) fn won(&self) -> bool {
        self.result == 3
    }
    pub(crate) fn tied(&self) -> bool {
        self.result == 2
    }
    pub(crate) fn is_unreported(&self) -> bool {
        self.result == 0
    }

    fn from_report(report: &Value) -> Self {
        let mut duel = Self::default();
        for (key, value) in extra_events(report) {
            if value.as_i64().is_none_or(|n| n <= 0) {
                continue;
            }
            let mut fields = key.split(',');
            if let (
                Some("DETAILED"),
                Some(group),
                Some(result @ ("1" | "2" | "3")),
                Some("rlv2_duel_result"),
                None,
            ) = (
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
            ) {
                let Ok(group) = group.parse::<u32>() else {
                    continue;
                };
                let group = i64::from(group);
                let result = result.parse::<i64>().expect("matched duel result");
                if result > duel.result || (result == duel.result && group < duel.group) {
                    duel = Self { result, group };
                }
            }
        }
        duel
    }
}

impl BattleFacts {
    fn from_report(report: &Value) -> Self {
        let stats = &report["battleData"]["stats"];
        let mut exits = BTreeMap::<String, i64>::new();
        let mut leaked_enemies = 0_i64;
        for entry in stats["enemyStats"].array_items() {
            let key = &entry["Key"];
            if battle_stats::enemy_counter(key) != Some("REACH_EXIT") {
                continue;
            }
            let Some(count) = entry.field_i64("Value").filter(|n| *n >= 0) else { continue; };
            leaked_enemies = leaked_enemies.saturating_add(count);
            if let Some(id) = key["enemyId"].as_str().filter(|id| !id.is_empty()) {
                let total = exits.entry(id.to_owned()).or_default();
                *total = total.saturating_add(count);
            }
        }
        Self {
            complete_state: report.field_i64("completeState").unwrap_or(0),
            kill_cnt: report.field_i64("killCnt").unwrap_or(0),
            leaked_enemies,
            enemy_exits: exits,
            interrupt: report.field_bool("interrupt").unwrap_or(false),
            give_up: report.field_bool("giveUp").unwrap_or(false),
            deployments: counts(&stats["charStats"], "charId", |key| battle_stats::char_counter(key) == Some("SPAWN")),
            skill_triggers: counts(&stats["skillTrigStats"], "skillId", |_| true),
            enemy_kills: counts(&stats["enemyStats"], "enemyId", battle_stats::enemy_killed),
            radian_kill_event: training::stage_event_count(report),
            hp_left: stats["leftHp"].as_i64().filter(|hp| *hp >= 0),
            total_heal_milli: stats["totalHeal"].as_f64()
                .filter(|heal| heal.is_finite() && *heal >= 0.0)
                .map(|heal| (heal * 1_000.0).round() as i64),
            duel: DuelFacts::from_report(report),
        }
    }
}

#[derive(Debug, Clone)]
pub struct BattleOutcome {
    pub common: BattleFacts,
    pub(crate) theme: ThemeFacts,
}

impl std::ops::Deref for BattleOutcome {
    type Target = BattleFacts;

    fn deref(&self) -> &BattleFacts {
        &self.common
    }
}

impl BattleOutcome {
    pub(crate) fn from_report(
        state: &mut PlayerState,
        pkg: &Package,
        report: &Value,
        sky_snapshot: Option<&str>,
    ) -> RuleResult<Self> {
        let active = crate::ext::ext_get(state, &["rlv2", "battle"]);
        let context = ReportContext::match_active(active.as_ref(), report, sky_snapshot)?;
        let theme = current_theme(state).unwrap_or_default();
        let common = BattleFacts::from_report(report);
        let theme = BattleRules::for_theme(&theme).report.read(state, pkg, report, &common, context);
        Ok(Self { common, theme })
    }

    pub(crate) fn perfect(&self) -> bool {
        self.complete_state == 3
    }

    pub(crate) fn perfect_after_damage(&self, (shield_loss, hp_loss): (i64, i64)) -> bool {
        hp_loss == 0 && (self.perfect() || shield_loss > 0)
    }

    pub(crate) fn victory(&self) -> bool {
        rank_passed(self.complete_state)
    }

    pub(crate) fn played_out(&self) -> bool {
        !self.give_up && !self.interrupt
    }
}

fn event_pairs(info: &Value) -> impl Iterator<Item = (&str, &Value)> {
    info.array_items().filter_map(|row| Some((row["Key"].as_str()?, &row["Value"])))
}

pub(crate) fn extra_events(report: &Value) -> impl Iterator<Item = (&str, &Value)> {
    let info = &report["battleData"]["stats"]["extraBattleInfo"];
    let keyed = info.object_entries().map(|(key, value)| (key.as_str(), value));
    keyed.chain(event_pairs(info))
}

pub(crate) fn event_values<'a>(info: &'a Value, key: &'a str) -> impl Iterator<Item = &'a Value> {
    info.get(key).into_iter().chain(
        event_pairs(info).filter_map(move |(name, value)| (name == key).then_some(value))
    )
}

pub(crate) fn first_event_count(report: &Value, key: &str) -> i64 {
    event_values(&report["battleData"]["stats"]["extraBattleInfo"], key)
        .find_map(Value::as_i64)
        .unwrap_or(0)
        .max(0)
}

pub(crate) fn max_event_count(report: &Value, matches: impl Fn(&str) -> bool) -> Option<i64> {
    extra_events(report)
        .filter(|(key, _)| matches(key))
        .filter_map(|(_, value)| value.as_i64().filter(|count| *count >= 0))
        .max()
}

pub(crate) fn simple_event_key(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix("SIMPLE,")?.split_once(',')
}

pub(crate) fn simple_counter(report: &Value, actor: &str, event: &str) -> Option<i64> {
    max_event_count(report, |key| simple_event_key(key) == Some((actor, event)))
        .map(|count| count.min(1_000))
}

pub(crate) fn logged_counter(report: &Value, suffix: &str) -> i64 {
    max_event_count(report, |key| key.rsplit(',').next() == Some(suffix))
        .unwrap_or(0)
        .min(999)
}

fn counts(rows: &Value, id: &str, accept: impl Fn(&Value) -> bool) -> BTreeMap<String, i64> {
    let mut result = BTreeMap::<String, i64>::new();
    for row in rows.array_items() {
        let key = &row["Key"];
        if !accept(key) {
            continue;
        }
        let Some(id) = key[id].as_str().filter(|id| !id.is_empty()) else {
            continue;
        };
        let Some(n) = battle_stats::nonnegative_stat(&row["Value"]).filter(|&n| n > 0) else {
            continue;
        };
        let total = result.entry(id.to_owned()).or_insert(0);
        *total = total.saturating_add(n);
    }
    result
}
