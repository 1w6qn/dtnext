use super::finish::{Rogue6, Rogue2, Rogue5, Legacy, Rogue1, Rogue3, Rogue4};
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

pub(in crate::rlv2::battle) struct ReportContext<'a> {
    active_id_matches: bool,
    sky: bool,
    snapshot: Option<&'a str>,
}

impl<'a> ReportContext<'a> {
    pub(in crate::rlv2::battle) fn match_active(active: Option<&Value>, report: &Value, snapshot: Option<&'a str>) -> RuleResult<Self> {
        let active_id_matches = active.and_then(|battle| battle["battleId"].as_str())
            .filter(|id| !id.is_empty()).is_some_and(|id| report["battleId"].as_str() == Some(id));
        let sky = active.is_some_and(|battle| {
            battle["stage"].as_str().is_some_and(|stage| stage.starts_with("ro5_sv_"))
        });
        RuleError::reject_if(sky && !active_id_matches, "战报与当前祸乱战斗不匹配")?;
        Ok(Self { active_id_matches, sky, snapshot })
    }
}

pub(in crate::rlv2::battle) trait ReportRules: Sync {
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
pub(in crate::rlv2::battle) enum ThemeFacts {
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

    pub(in crate::rlv2::battle) fn totem_box_gold(&self) -> i64 {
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

    pub(in crate::rlv2::battle) fn sky(&self) -> Option<&SkyFacts> {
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
