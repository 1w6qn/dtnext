use super::{MedalDef, param_num};
use crate::activity::tables::first_detail;
use dtnext_data::Package;

// 官服未完成的标记章 val 为 []，单次达成的计数章则从 [[0,1]] 开始。
#[derive(Clone, Copy)]
pub enum MedalGoal {
    Flag,
    Count(i64),
}

impl MedalDef {
    pub fn goal(&self, package: &Package) -> Option<MedalGoal> {
        if let Some(counter) = &self.counter {
            return counter.target.map(MedalGoal::Count);
        }
        let params = &self.params;
        let count = |index: usize| -> Option<i64> {
            Some(params.get(index)?.split(';').filter(|s| !s.trim().is_empty()).count() as i64)
        };
        let entries = |field: &str, key: &str| -> Option<i64> {
            Some(first_detail(package, field, params.first()?)?.list(key)?.len() as i64)
        };
        let target = match self.template.as_str() {
            "" | "CampaignsComplete" | "CharStoryUnlock" | "PassStageKilled"
            | "PassStageWithDetailDiffCountMore" | "PassStageWithLessDeploy"
            | "PassStageWithReedResidue" | "PassStageWithSimpleCountLess"
            | "PassStageWithSimpleCountMore" | "PassStageWithSimpleTokenCountLess"
            | "PassStageWithSimpleTokenCountMax" | "PassStageWithSimpleTokenCountMore"
            | "PassStageWithoutBossShield" | "SimpleTokenCountMoreInManyStages" => return Some(MedalGoal::Flag),
            "Act42D0UnlockArea" | "ActMultiV3CompleteSimpleEvent"
            | "ActVecBreakV2LevelSimpleEventAtLeast" | "ActVecBreakV2PassStageWithEnemyKilled"
            | "ActVecBreakV2PassStageWithSkillUsed" | "ActivityAct38d1DimScoreTotal"
            | "ActivityArkhubAlterCollect" | "ActivityAutoChessPassGame" | "ActivityEnemyDuelRank"
            | "ActivityPassStageWithSimpleTokenCountMore" | "ActivitySandboxAchieveEnding"
            | "ArkodcVarSeqAtLeast" | "AutoChessBondAtLeastLayer" | "CharEvolvePhase"
            | "CrisisStageScoreBeforeTime" | "CrisisStageScoreSome" | "CrisisV2DimScoreSome"
            | "CrisisV2DimScoreTotal" | "GotItemBeforeTime" | "PassStageKilledLess"
            | "PassStageWithActiveLess" | "PassStageWithAtLeast" | "PassStageWithBossRush"
            | "PassStageWithCutTree" | "PassStageWithDeadInLess" | "PassStageWithEnemyActiveLess"
            | "PassStageWithKillSurvive" | "PassStageWithTechTree" | "PassStageWithTower"
            | "PassStageWithTrapSurvived" | "PassStageWithTrapSurvivedLess" | "PassTower"
            | "RecalRuneStageScoreSome" | "Rlv2EndingWithModeGrade" | "Sbv2CatchAnimal"
            | "Sbv2FinishQuest" | "Sbv2PassRiftLevel" | "Sbv2PlaceBuilding" | "Sbv3QuestFinish" => 1,
            "PassStageSome" => self.stages.as_deref()?.target,
            "GotChars" | "GotCharsBeforeTime" | "CharPotential" => count(0)?,
            "MissionCompleteSome" => param_num(params, 1, count(0)?),
            "ActVecBreakV2PassStageBeforeTime" => count(2)?,
            "UnlockStoryGroup" => self.story_ids.as_deref()?.len() as i64,
            "Act1ArcadeCollectAllBadge" => entries("TypeActArcadeData", "BadgeDataDict")?,
            "Act55sideCompleteAllNewspaper" => entries("TypeAct55SideData", "NewspaperDataMap")?,
            "Act25SideFinInvestigation" | "ActivityFinishCharCardTask"
            | "ActivityLikeOperaComment" | "BuildingGotFurnitureThemeCount"
            | "CampaignsDiamondLimit" | "CharEvolveCount" | "CharFavorCount" | "CharNum"
            | "CharSkillCount" | "CharSkillSpecCount" | "JoinGameDays" | "PlayerLevel" => param_num(params, 0, 0),
            "Act1FootballScores" | "Act1HalfidleUpgradeChar" | "Act29SideInvestigateDailyNPC"
            | "Act29SideSyncthesizeMelody" | "Act35SideFinishCarving" | "Act38SideCompletePuzzle"
            | "Act42D0FinishChallenge" | "Act42D0UseAssistPassStage" | "Act42sideUnlockGunCnt"
            | "ActMultiV3CommitAlbum" | "ActMultiV3GainTitle" | "ActivityAct38d1UseAssist"
            | "ActivityAutoChessBandBadgeCount" | "ActivityAutoChessCharChessUpgrade"
            | "ActivityAutoChessPassWithBandAccumulative"
            | "ActivityAutoChessPassWithBondAccumulative" | "ActivityCasimirReadNews"
            | "ActivityCharmRecycleReward" | "ActivityCostAgenda" | "ActivityMilestonePoint"
            | "ActivityReachPrestigeLevel" | "ActivitySandboxCreateItem"
            | "ActivityTechTreeActive" | "ActivityTreasureGain" | "ActivityUnlockSiracusaArea"
            | "AutoChessMissionsSome" | "CharmUnlock" | "GainCarAccessories"
            | "GainSixStarGroupPoint" | "PassStoryStageSome" | "Rlv2BpLevel" | "Rlv2CollectRelic"
            | "Rlv2EndingCollect" | "Rlv2GetTeamReward" | "Rlv2UnlockBand" | "Sbv2KillBoss"
            | "Sbv2UnlockCook" | "Sbv2UnlockTech" | "Sbv2UpgradeBase" | "Sbv3BaseUpgrade"
            | "Sbv3BattleTaskCount" | "Sbv3ClearDebris" | "Sbv3ElectricScore" | "Sbv3GainCookbook"
            | "Sbv3PassDungeon" | "Sbv3TechUnlock" => param_num(params, 1, 0),
            "Act55sideNewspaperScore" | "ActMultiV3DefenceWave" | "ActMultiV3FootballGoal"
            | "ActMultiV3StageDefenceDamage" | "ActMultiV3StageStar" | "ActMultiV3TotalStar"
            | "ActMultiplayVerify2PassStageWithScore" | "ActMultiplayVerify2StageTotalScore"
            | "ActVecBreakV2PassStageWithBuff" | "ActivityAct38d1DimScoreSome"
            | "ActivityAct38d1UnlockNodeSome" | "ActivityArkhubCreatureCollect"
            | "ActivityArkhubPixelCollect" | "ActivityMilestoneReward" | "CrisisTaskSome"
            | "CrisisTempClearSome" | "CrisisUnlockPermRuneSome" | "CrisisV2NodeSome"
            | "Sbv2SurviveDays" | "Sbv3DeployBuilding" => param_num(params, 2, 0),
            "Sbv3DungeonKillEnemyType" => param_num(params, 3, 0),
            _ => return None,
        };
        (target > 0).then_some(MedalGoal::Count(target))
    }
}
