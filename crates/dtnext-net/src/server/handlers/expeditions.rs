use super::*;

pub(super) async fn dispatch(ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        handler,
        clock,
        state,
        uid,
        body,
        endpoint,
        ..
    } = ctx;
    match handler {
        Handler::SandboxV2ChangeTopic
        | Handler::SandboxV2PinTopic
        | Handler::SandboxV2Alchemy
        | Handler::SandboxV2BaseUpgrade
        | Handler::SandboxV2BattleFinish
        | Handler::SandboxV2BattleStart
        | Handler::SandboxV2Build
        | Handler::SandboxV2Cook
        | Handler::SandboxV2CreateGame
        | Handler::SandboxV2DiscardAp
        | Handler::SandboxV2EatFood
        | Handler::SandboxV2EnterChallenge
        | Handler::SandboxV2EventChoice
        | Handler::SandboxV2ExitChallenge
        | Handler::SandboxV2Extract
        | Handler::SandboxV2GetChallengeReward
        | Handler::SandboxV2GuideLoad
        | Handler::SandboxV2HomeBuildSave
        | Handler::SandboxV2Load
        | Handler::SandboxV2MonthBattleFinish
        | Handler::SandboxV2MonthBattleStart
        | Handler::SandboxV2NextDay
        | Handler::SandboxV2RacingBattleFinish
        | Handler::SandboxV2RacingBattleStart
        | Handler::SandboxV2RacingLearnTalent
        | Handler::SandboxV2RacingRegister
        | Handler::SandboxV2RacingRelease
        | Handler::SandboxV2RacingSaveMark
        | Handler::SandboxV2RemoveSupply
        | Handler::SandboxV2RiftClose
        | Handler::SandboxV2RiftCreate
        | Handler::SandboxV2RiftSetDifficulty
        | Handler::SandboxV2RiftSetTeam
        | Handler::SandboxV2RiftSettle
        | Handler::SandboxV2SetSquad
        | Handler::SandboxV2SetSupply
        | Handler::SandboxV2SettleChallenge
        | Handler::SandboxV2SettleDay
        | Handler::SandboxV2SettleGame
        | Handler::SandboxV2ShopBuy
        | Handler::SandboxV2StartMission
        | Handler::SandboxV2SwitchMode
        | Handler::SandboxV2ToLoad
        | Handler::SandboxV2UnlockTech => {
            game_modes::sandbox_v2::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::SandboxV3BattleFinish
        | Handler::SandboxV3BattleStart
        | Handler::SandboxV3ChangeDefend
        | Handler::SandboxV3ChooseBand
        | Handler::SandboxV3CreateGame
        | Handler::SandboxV3DailyRecruit
        | Handler::SandboxV3EatFood
        | Handler::SandboxV3EventChoice
        | Handler::SandboxV3GetDailyRecruitList
        | Handler::SandboxV3GiveUpGame
        | Handler::SandboxV3HomeEnter
        | Handler::SandboxV3HomeSave
        | Handler::SandboxV3HomeShopBuy
        | Handler::SandboxV3HomeShopSell
        | Handler::SandboxV3HomeUpgrade
        | Handler::SandboxV3InitRecruit
        | Handler::SandboxV3NextDay
        | Handler::SandboxV3ProductionHarvest
        | Handler::SandboxV3ProductionRefresh
        | Handler::SandboxV3SettleGame
        | Handler::SandboxV3ShopBuy
        | Handler::SandboxV3ShopBuyRecruit
        | Handler::SandboxV3ShopRefresh
        | Handler::SandboxV3ShopSell
        | Handler::SandboxV3SwitchMode
        | Handler::SandboxV3UnlockTech => {
            game_modes::sandbox_v3::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Rlv2CreateGame
            | Handler::Rlv2ChooseInitialRelic
            | Handler::Rlv2ChooseInitialExploreTool
            | Handler::Rlv2ChooseInitialRecruitSet
            | Handler::Rlv2GiveUpGame
            | Handler::Rlv2FinishEvent
            | Handler::Rlv2CopperRedraw
            | Handler::Rlv2CopperConfirmDraw
            | Handler::Rlv2CopperChange
            | Handler::Rlv2CopperGild
            | Handler::Rlv2ConfirmPredict
            | Handler::Rlv2UseTotem
            | Handler::Rlv2ReadEndingChange
            | Handler::Rlv2NodeMissionConfirm
            | Handler::Rlv2NodeMissionGiveUp
            | Handler::Rlv2NodeMissionCloseTip
            | Handler::Rlv2SetPinned
            | Handler::Rlv2MoveAndBattleStart
            | Handler::Rlv2MoveTo
            | Handler::Rlv2SelectChoice
            | Handler::Rlv2ActiveRecruitTicket
            | Handler::Rlv2RecruitChar
            | Handler::Rlv2CloseRecruitTicket
            | Handler::Rlv2GetTicketAssistList
            | Handler::Rlv2RecruitAssistChar
            | Handler::Rlv2StashRecruitTicket
            | Handler::Rlv2UseStashedTicket
            | Handler::Rlv2DiceChoice
            | Handler::Rlv2GameSettle
            | Handler::Rlv2ShopAction
            | Handler::Rlv2BuyGoods
            | Handler::Rlv2LeaveShop
            | Handler::Rlv2RefreshShop
            | Handler::Rlv2ShopBattleStart
            | Handler::Rlv2BankPut
            | Handler::Rlv2BankWithdraw
            | Handler::Rlv2ConfirmTraderReturn
            | Handler::Rlv2ConfirmZoneReward
            | Handler::Rlv2RerollNode
            | Handler::Rlv2LoseFragment
            | Handler::Rlv2UseInspiration
            | Handler::Rlv2SetTroopCarry
            | Handler::Rlv2Alchemy
            | Handler::Rlv2AlchemyReward
            | Handler::Rlv2UpgradeNode
            | Handler::Rlv2BattleFinish
            | Handler::Rlv2ChooseBattleReward
            | Handler::Rlv2FinishBattleReward
            | Handler::Rlv2ScrapChangeVehicle
            | Handler::Rlv2ScrapLoseScrap
            | Handler::Rlv2ScrapIdentify
            | Handler::Rlv2ExpeditionChoice
            | Handler::Rlv2ConfirmExpeditionReturn
            | Handler::Rlv2UnlockBuff
            | Handler::Rlv2RefreshMonthMission
            | Handler::Rlv2ClaimSamples
            | Handler::Rlv2PurchaseLevels
            | Handler::Rlv2SacrificeChoice
            | Handler::Rlv2SpecialZoneLeave
            | Handler::Rlv2GridZoneMoveTo
            | Handler::Rlv2GridZoneMoveAndBattleStart
            | Handler::Rlv2GridZoneEmptyStep
            | Handler::Rlv2GridZoneReadStepZero => {
            game_modes::rlv2::dispatch(
                handler,
                game_modes::rlv2::Context {
                    state: &state,
                    uid: &uid,
                    body: &body,
                    clock,
                    status: endpoint.status,
                },
            )
            .await
        }
        _ => unreachable!("handler dispatched to the wrong domain"),
    }
}
