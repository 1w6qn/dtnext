//! Facts and effects of an accepted battle outcome.

pub(in crate::rlv2) mod facts {
    use crate::rlv2::*;
    use crate::rlv2::battle::policy::{BattleRules, report::{ReportContext, ThemeFacts}};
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
        pub(in crate::rlv2) fn won(&self) -> bool {
            self.result == 3
        }
        pub(in crate::rlv2) fn tied(&self) -> bool {
            self.result == 2
        }
        pub(in crate::rlv2) fn is_unreported(&self) -> bool {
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
        pub(in crate::rlv2) theme: ThemeFacts,
    }

    impl std::ops::Deref for BattleOutcome {
        type Target = BattleFacts;

        fn deref(&self) -> &BattleFacts {
            &self.common
        }
    }

    impl BattleOutcome {
        pub(in crate::rlv2) fn from_report(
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
}

pub(in crate::rlv2) mod damage {
    use crate::rlv2::{add_hp, add_property_i64};
    use dtnext_rules_core::prelude::*;

    #[derive(Clone, Copy, Default, Eq, PartialEq)]
    pub(in crate::rlv2) struct Damage {
        pub shield: i64,
        pub hp: i64,
    }

    impl From<(i64, i64)> for Damage {
        fn from((shield, hp): (i64, i64)) -> Self {
            Self { shield, hp }
        }
    }

    impl Damage {
        pub(in crate::rlv2) fn add(&mut self, (shield, hp): (i64, i64)) {
            self.shield = self.shield.saturating_add(shield);
            self.hp = self.hp.saturating_add(hp);
        }

        pub(in crate::rlv2) fn apply(self, player: &mut Value) {
            add_property_i64(player, "shield", -self.shield);
            add_hp(player, "current", -self.hp);
        }

        pub(in crate::rlv2) fn pair(self) -> (i64, i64) {
            (self.shield, self.hp)
        }
    }

    /// The report's leftHp combines the two permanent pools. A theme may add
    /// extra loss or supply an authored per-enemy fallback; splitting always
    /// spends shields first and caps damage at the actual pre-hit balance.
    pub(in crate::rlv2) struct Life {
        pub hp: i64,
        pub max_hp: i64,
        pub shield: i64,
    }

    impl Life {
        pub(in crate::rlv2) fn at_start(snapshot: &Value, player: &Value) -> Self {
            let property = snapshot.get("baseline").unwrap_or(&player["property"]);
            let hp = property["hp"]["current"].i64_or_zero().max(0);
            Self {
                hp, max_hp: property["hp"]["max"].as_i64().unwrap_or(hp),
                shield: property["shield"].i64_or_zero().max(0),
            }
        }

        pub(in crate::rlv2) fn missing(&self, hp_left: i64) -> i64 {
            self.hp
                .saturating_add(self.shield)
                .saturating_sub(hp_left)
                .max(0)
        }

        pub(in crate::rlv2) fn split(&self, loss: i64) -> Damage {
            let loss = loss.max(0);
            Damage {
                shield: loss.min(self.shield),
                hp: loss.saturating_sub(self.shield).clamp(0, self.hp),
            }
        }

        pub(in crate::rlv2) fn survives(&self, damage: Damage) -> bool {
            self.hp > damage.hp
        }
    }
}

pub(in crate::rlv2) mod report {
    use crate::rlv2::battle::policy::finish::{Rogue6, Rogue2, Rogue5, Legacy, Rogue1, Rogue3, Rogue4};
    use crate::rlv2::{
        battle::facts::{BattleFacts, BattleOutcome, logged_counter},
        portal::sky_battle,
        rogue_1::battle as rogue_1,
        rogue_2::{archive as sea_archive, combat as sea, story as sea_story},
        rogue_3::chaos,
        rogue_4::relics as rogue_4,
        rogue_5::mechanics as garden,
        rogue_6::{battle as grid, difficulty, relics, story},
    };
    use dtnext_rules_core::prelude::*;

    pub(in crate::rlv2) struct ReportContext<'a> {
        active_id_matches: bool,
        sky: bool,
        snapshot: Option<&'a str>,
    }

    impl<'a> ReportContext<'a> {
        pub(in crate::rlv2) fn match_active(active: Option<&Value>, report: &Value, snapshot: Option<&'a str>) -> RuleResult<Self> {
            let active_id_matches = active.and_then(|battle| battle["battleId"].as_str())
                .filter(|id| !id.is_empty()).is_some_and(|id| report["battleId"].as_str() == Some(id));
            let sky = active.is_some_and(|battle| {
                battle["stage"].as_str().is_some_and(|stage| stage.starts_with("ro5_sv_"))
            });
            RuleError::reject_if(sky && !active_id_matches, "战报与当前祸乱战斗不匹配")?;
            Ok(Self { active_id_matches, sky, snapshot })
        }
    }

    pub(in crate::rlv2) trait ReportRules: Sync {
        fn read(&self, _state: &mut PlayerState, _pkg: &Package, _report: &Value, _common: &BattleFacts, _sky: ReportContext<'_>) -> ThemeFacts { ThemeFacts::None }
    }
    impl ReportRules for Legacy {}
    impl ReportRules for Rogue1 {
        fn read(&self, _state: &mut PlayerState, pkg: &Package, report: &Value, _common: &BattleFacts, _sky: ReportContext<'_>) -> ThemeFacts {
            ThemeFacts::Rogue1(rogue_1::report(pkg, report))
        }
    }
    impl ReportRules for Rogue2 {
        fn read(&self, _state: &mut PlayerState, pkg: &Package, report: &Value, common: &BattleFacts, _sky: ReportContext<'_>) -> ThemeFacts {
            ThemeFacts::Rogue2(Rogue2Facts {
                knight_lost: sea_story::knight_lost(pkg, report),
                healing: common.total_heal_milli.unwrap_or_default(),
                drifter_escapes: sea_archive::drifter_escapes(report),
                endbook: sea_story::endbook_battle_facts(report),
                relic_kills: logged_counter(report, sea::BATTLE_KILL_COUNTER),
            })
        }
    }
    impl ReportRules for Rogue3 {
        fn read(&self, state: &mut PlayerState, pkg: &Package, report: &Value, _common: &BattleFacts, _sky: ReportContext<'_>) -> ThemeFacts {
            ThemeFacts::Rogue3(state.get(&["rlv2", "current"]).map_or(0, |c| chaos::box_gold(pkg, &c, report)))
        }
    }
    impl ReportRules for Rogue4 {
        fn read(&self, _state: &mut PlayerState, pkg: &Package, report: &Value, _common: &BattleFacts, context: ReportContext<'_>) -> ThemeFacts {
            ThemeFacts::Rogue4(rogue_4::battle_facts(pkg, report, context.active_id_matches))
        }
    }
    impl ReportRules for Rogue5 {
        fn read(&self, _state: &mut PlayerState, pkg: &Package, report: &Value, _common: &BattleFacts, context: ReportContext<'_>) -> ThemeFacts {
            let sky = if context.sky {
                SkyFacts { snapshot: context.snapshot.and_then(sky_battle::decode), counts: sky_battle::counts(report) }
            } else { SkyFacts::default() };
            ThemeFacts::Rogue5(garden::battle_report(pkg, report, context.active_id_matches), sky)
        }
    }
    impl ReportRules for Rogue6 {
        fn read(&self, _state: &mut PlayerState, pkg: &Package, report: &Value, common: &BattleFacts, context: ReportContext<'_>) -> ThemeFacts {
            ThemeFacts::Rogue6(Rogue6Facts {
                dog_exits: difficulty::dog_exit_count(pkg, report, &common.enemy_exits),
                shop: grid::shop_battle_facts(report, context.active_id_matches, &common.enemy_exits, &common.enemy_kills),
                ending: story::battle_facts(pkg, report),
                artifact_kills: relics::triggers::artifact_kills(report),
            })
        }
    }

    #[derive(Debug, Clone, Default)]
    pub(in crate::rlv2) enum ThemeFacts {
        #[default]
        None,
        Rogue1(rogue_1::Rogue1BattleFacts),
        Rogue2(Rogue2Facts),
        Rogue3(i64),
        Rogue4(rogue_4::BattleFacts),
        Rogue5(garden::Rogue5BattleFacts, SkyFacts),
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
        pub shop: grid::ShopBattleFacts,
        pub ending: story::ExplorerBattleFacts,
        pub artifact_kills: i64,
    }

    #[derive(Debug, Clone, Default)]
    pub(in crate::rlv2) struct SkyFacts {
        pub snapshot: Option<sky_battle::SkyBattleSnapshot>,
        pub counts: Option<[i32; 2]>,
    }

    impl BattleOutcome {
        pub(in crate::rlv2) fn rogue_1(&self) -> Option<&rogue_1::Rogue1BattleFacts> {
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

        pub(in crate::rlv2) fn totem_box_gold(&self) -> i64 {
            if let ThemeFacts::Rogue3(gold) = &self.theme {
                *gold
            } else {
                0
            }
        }

        pub(in crate::rlv2) fn rogue_4(&self) -> Option<&rogue_4::BattleFacts> {
            if let ThemeFacts::Rogue4(facts) = &self.theme {
                Some(facts)
            } else {
                None
            }
        }

        pub(in crate::rlv2) fn rogue_5(&self) -> Option<&garden::Rogue5BattleFacts> {
            if let ThemeFacts::Rogue5(facts, _) = &self.theme {
                Some(facts)
            } else {
                None
            }
        }

        pub(in crate::rlv2) fn sky(&self) -> Option<&SkyFacts> {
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

    }
}
