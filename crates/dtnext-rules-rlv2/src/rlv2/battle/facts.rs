use super::super::*;
use dtnext_rules_core::prelude::*;
use std::collections::BTreeMap;

/// Facts from the client report, before applying any theme-specific losses,
/// rewards, or victory rules.
#[derive(Debug, Clone)]
pub struct BattleFacts {
    pub complete_state: i64,
    pub kill_cnt: i64,
    pub leaked_enemies: i64,
    pub interrupt: bool,
    pub give_up: bool,
    pub deployments: BTreeMap<String, i64>,
    pub skill_triggers: BTreeMap<String, i64>,
    pub enemy_kills: BTreeMap<String, i64>,
    pub radian_kill_event: i64,
    pub hp_left: Option<i64>,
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
        let leaked_enemies = stats["enemyStats"]
            .array_items()
            .filter(|entry| {
                entry.pointer("/Key/counterType").is_some_and(|kind| {
                    kind.as_i64() == Some(2) || kind.as_str() == Some("REACH_EXIT")
                })
            })
            .filter_map(|entry| entry.field_i64("Value"))
            .fold(0_i64, |sum, n| sum.saturating_add(n.max(0)));
        Self {
            complete_state: report.field_i64("completeState").unwrap_or(0),
            kill_cnt: report.field_i64("killCnt").unwrap_or(0),
            leaked_enemies,
            interrupt: report.field_bool("interrupt").unwrap_or(false),
            give_up: report.field_bool("giveUp").unwrap_or(false),
            deployments: counts(stats, "charStats", "charId", Some("SPAWN")),
            skill_triggers: counts(stats, "skillTrigStats", "skillId", None),
            enemy_kills: counts(stats, "enemyStats", "enemyId", Some("HP_ZERO")),
            radian_kill_event: training::stage_event_count(report),
            hp_left: stats["leftHp"].as_i64().filter(|hp| *hp >= 0),
            duel: DuelFacts::from_stats(stats),
        }
    }
}

#[derive(Debug, Clone)]
pub struct BattleOutcome {
    pub common: BattleFacts,
    theme: ThemeFacts,
}

#[derive(Debug, Clone, Default)]
enum ThemeFacts {
    #[default]
    None,
    Rogue1(rogue_1_battle::Rogue1BattleFacts),
    Rogue2(Rogue2Facts),
    Rogue3(i64),
    Rogue4(rogue_4_relics::BattleFacts),
    Rogue5(rogue_5_mechanics::Rogue5BattleFacts, SkyFacts),
    Rogue6(Rogue6Facts),
}

#[derive(Debug, Clone)]
pub(in crate::rlv2) struct Rogue2Facts {
    pub knight_lost: bool,
    pub healing: i64,
    pub drifter_escapes: i64,
    pub endbook: u8,
    pub relic_kills: i64,
}

#[derive(Debug, Clone)]
pub(in crate::rlv2) struct Rogue6Facts {
    pub dog_exits: i64,
    pub trader_escaped: bool,
    pub ending: rogue_6_story::ExplorerBattleFacts,
    pub artifact_kills: i64,
}

#[derive(Debug, Clone, Default)]
pub(in crate::rlv2) struct SkyFacts {
    pub snapshot: Option<portal::sky_battle::SkyBattleSnapshot>,
    pub counts: Option<[i32; 2]>,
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
        let sky_battle = active.as_ref().is_some_and(|battle| {
            battle["stage"]
                .as_str()
                .is_some_and(|stage| stage.starts_with("ro5_sv_"))
        });
        RuleError::reject_if(
            sky_battle
                && report["battleId"].as_str()
                    != active.as_ref().and_then(|b| b["battleId"].as_str()),
            "战报与当前祸乱战斗不匹配",
        )?;
        let theme = match current_theme(state).as_deref() {
            Some("rogue_1") => ThemeFacts::Rogue1(rogue_1_battle::report(pkg, report)),
            Some("rogue_2") => ThemeFacts::Rogue2(Rogue2Facts {
                knight_lost: rogue_2_story::knight_lost(report),
                healing: report["battleData"]["stats"]["totalHeal"]
                    .as_f64()
                    .map_or(0, |heal| (heal.max(0.0) * 1000.0).round() as i64),
                drifter_escapes: rogue_2_archive::drifter_escapes(report),
                endbook: rogue_2_story::endbook_battle_facts(report),
                relic_kills: logged_counter(report, rogue_2_combat::BATTLE_KILL_COUNTER),
            }),
            Some("rogue_3") => ThemeFacts::Rogue3(
                state
                    .get(&["rlv2", "current"])
                    .map_or(0, |c| rogue_3_chaos::box_gold(pkg, &c, report)),
            ),
            Some("rogue_4") => ThemeFacts::Rogue4(rogue_4_relics::battle_facts(pkg, report)),
            Some("rogue_5") => {
                let sky = if sky_battle {
                    SkyFacts {
                        snapshot: sky_snapshot.and_then(portal::sky_battle::decode),
                        counts: portal::sky_battle::counts(report),
                    }
                } else {
                    SkyFacts::default()
                };
                ThemeFacts::Rogue5(rogue_5_mechanics::battle_report(report), sky)
            }
            Some("rogue_6") => ThemeFacts::Rogue6(Rogue6Facts {
                dog_exits: rogue_6_difficulty::dog_exit_count(report),
                trader_escaped: rogue_6_battle::trader_escaped(report),
                ending: rogue_6_story::battle_facts(pkg, report),
                artifact_kills: rogue_6_relics::triggers::artifact_kills(report),
            }),
            _ => ThemeFacts::None,
        };
        Ok(Self {
            common: BattleFacts::from_report(report),
            theme,
        })
    }

    pub(in crate::rlv2) fn rogue_1(&self) -> Option<&rogue_1_battle::Rogue1BattleFacts> {
        if let ThemeFacts::Rogue1(facts) = &self.theme {
            Some(facts)
        } else {
            None
        }
    }

    pub(in crate::rlv2) fn rogue_2(&self) -> Option<&Rogue2Facts> {
        if let ThemeFacts::Rogue2(facts) = &self.theme {
            Some(facts)
        } else {
            None
        }
    }

    pub(super) fn totem_box_gold(&self) -> i64 {
        if let ThemeFacts::Rogue3(gold) = &self.theme {
            *gold
        } else {
            0
        }
    }

    pub(in crate::rlv2) fn rogue_4(&self) -> Option<&rogue_4_relics::BattleFacts> {
        if let ThemeFacts::Rogue4(facts) = &self.theme {
            Some(facts)
        } else {
            None
        }
    }

    pub(in crate::rlv2) fn rogue_5(&self) -> Option<&rogue_5_mechanics::Rogue5BattleFacts> {
        if let ThemeFacts::Rogue5(facts, _) = &self.theme {
            Some(facts)
        } else {
            None
        }
    }

    pub(super) fn sky(&self) -> Option<&SkyFacts> {
        if let ThemeFacts::Rogue5(_, facts) = &self.theme {
            Some(facts)
        } else {
            None
        }
    }

    pub(in crate::rlv2) fn rogue_6(&self) -> Option<&Rogue6Facts> {
        if let ThemeFacts::Rogue6(facts) = &self.theme {
            Some(facts)
        } else {
            None
        }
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
