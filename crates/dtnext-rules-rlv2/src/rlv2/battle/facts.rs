use super::super::*;
use super::policy::{BattleRules, report::{ReportContext, ThemeFacts}};
use dtnext_rules_core::prelude::*;
use std::collections::BTreeMap;

/// Facts from the client report, before applying any theme-specific losses,
/// rewards, or victory rules.
#[derive(Debug, Clone)]
pub struct BattleFacts {
    pub complete_state: i64,
    pub kill_cnt: i64,
    pub leaked_enemies: i64,
    pub(in crate::rlv2) enemy_exits: BTreeMap<String, i64>,
    pub interrupt: bool,
    pub give_up: bool,
    pub deployments: BTreeMap<String, i64>,
    pub skill_triggers: BTreeMap<String, i64>,
    pub enemy_kills: BTreeMap<String, i64>,
    pub radian_kill_event: i64,
    pub hp_left: Option<i64>,
    pub(in crate::rlv2) total_heal_milli: Option<i64>,
    pub(in crate::rlv2) duel: DuelFacts,
}

#[derive(Debug, Clone, Default)]
pub(in crate::rlv2) struct DuelFacts {
    result: i64,
    pub(in crate::rlv2) group: i64,
}

impl DuelFacts {
    pub(super) fn won(&self) -> bool {
        self.result == 3
    }
    pub(super) fn tied(&self) -> bool {
        self.result == 2
    }
    pub(super) fn is_unreported(&self) -> bool {
        self.result == 0
    }

    fn from_stats(stats: &Value) -> Self {
        let extra = &stats["extraBattleInfo"];
        let keyed = extra.object_entries().map(|(k, v)| (k.as_str(), v));
        let pairs = extra
            .array_items()
            .filter_map(|r| Some((r["Key"].as_str()?, &r["Value"])));
        let mut duel = Self::default();
        for (key, value) in keyed.chain(pairs) {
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
            if key["counterType"].as_i64() != Some(2) && key["counterType"].as_str() != Some("REACH_EXIT") {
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
            deployments: counts(stats, "charStats", "charId", Some("SPAWN")),
            skill_triggers: counts(stats, "skillTrigStats", "skillId", None),
            enemy_kills: counts(stats, "enemyStats", "enemyId", Some("HP_ZERO")),
            radian_kill_event: training::stage_event_count(report),
            hp_left: stats["leftHp"].as_i64().filter(|hp| *hp >= 0),
            total_heal_milli: stats["totalHeal"].as_f64()
                .filter(|heal| heal.is_finite() && *heal >= 0.0)
                .map(|heal| (heal * 1_000.0).round() as i64),
            duel: DuelFacts::from_stats(stats),
        }
    }
}

#[derive(Debug, Clone)]
pub struct BattleOutcome {
    pub common: BattleFacts,
    pub(super) theme: ThemeFacts,
}

impl std::ops::Deref for BattleOutcome {
    type Target = BattleFacts;

    fn deref(&self) -> &BattleFacts {
        &self.common
    }
}

impl BattleOutcome {
    pub(super) fn from_report(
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

    pub(in crate::rlv2) fn perfect(&self) -> bool {
        self.complete_state == 3
    }

    pub(in crate::rlv2) fn perfect_after_damage(&self, (shield_loss, hp_loss): (i64, i64)) -> bool {
        hp_loss == 0 && (self.perfect() || shield_loss > 0)
    }

    pub(in crate::rlv2) fn victory(&self) -> bool {
        self.complete_state >= 2
    }

    pub(in crate::rlv2) fn played_out(&self) -> bool {
        !self.give_up && !self.interrupt
    }
}

/// A named native receipt is identified by the complete kind, actor and event.
/// Old and new report envelopes are alternatives, not additive receipts.
pub(in crate::rlv2) fn simple_counter(report: &Value, actor: &str, event: &str) -> Option<i64> {
    let info = &report["battleData"]["stats"]["extraBattleInfo"];
    let keyed = info.object_entries().map(|(key, value)| (key.as_str(), value));
    let pairs = info.array_items().filter_map(|row| Some((row["Key"].as_str()?, &row["Value"])));
    keyed.chain(pairs)
        .filter(|(key, _)| key.strip_prefix("SIMPLE,").and_then(|fields| fields.split_once(','))
            == Some((actor, event)))
        .filter_map(|(_, value)| value.as_i64().filter(|count| *count >= 0))
        .max()
        .map(|count| count.min(1_000))
}

pub(in crate::rlv2) fn logged_counter(report: &Value, suffix: &str) -> i64 {
    let info = &report["battleData"]["stats"]["extraBattleInfo"];
    let values = info
        .array_items()
        .filter_map(|r| Some((r["Key"].as_str()?, &r["Value"])));
    let keyed = info
        .object_entries()
        .map(|(key, value)| (key.as_str(), value));
    values
        .chain(keyed)
        .filter(|(key, _)| key.rsplit(',').next() == Some(suffix))
        .filter_map(|(_, value)| value.as_i64())
        .max()
        .unwrap_or(0)
        .clamp(0, 999)
}

fn counts(stats: &Value, branch: &str, id: &str, kind: Option<&str>) -> BTreeMap<String, i64> {
    let mut result = BTreeMap::<String, i64>::new();
    for row in stats[branch].array_items() {
        let key = &row["Key"];
        if kind.is_some_and(|kind| {
            key["counterType"].as_str() != Some(kind) && key["counterType"].as_i64() != Some(0)
        }) || key["isInvalidKilled"].as_bool() == Some(true)
        {
            continue;
        }
        let Some(id) = key[id].as_str().filter(|id| !id.is_empty()) else {
            continue;
        };
        let Some(n) = row["Value"].as_i64().filter(|&n| n > 0) else {
            continue;
        };
        let total = result.entry(id.to_owned()).or_insert(0);
        *total = total.saturating_add(n);
    }
    result
}
