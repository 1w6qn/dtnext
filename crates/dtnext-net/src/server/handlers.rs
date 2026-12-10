//! 契约路由的静态分发；各业务模块负责请求与响应。

use super::*;
use crate::bindings::{self, PlayerContext};

pub(super) mod account;
mod base_routes;
mod combat;
mod challenge_modes;
mod crisis;
mod economy;
mod event_routes;
mod expeditions;
mod mail;
mod multiplayer_routes;
mod operators;
mod payments;
mod profile;
mod progression;
mod tower;
pub(super) mod read_routes;
pub(super) mod battle_support;

pub(super) struct PostContext<'a> {
    pub(super) handler: Handler,
    pub(super) endpoint: &'static dtnext_contract::Endpoint,
    pub(super) path: &'static str,
    pub(super) clock: Clock,
    pub(super) state: Arc<ServerState>,
    pub(super) uid: String,
    pub(super) body: Bytes,
    pub(super) accept_gzip: bool,
    pub(super) content_type: String,
    pub(super) origin: String,
    pub(super) host: &'a str,
    pub(super) external_headers: Option<hyper::HeaderMap>,
    pub(super) pixel_reviewer: bool,
    pub(super) loginout_secret: Option<hyper::header::HeaderValue>,
}

pub(super) enum Route {
    Read(read_routes::ReadRoute),
    Post(PostRoute),
}

pub(super) enum PostRoute {
    Bound(dtnext_contract::BoundHandler),
    Account,
    BaseRoutes,
    Combat,
    ChallengeModes,
    Crisis,
    Economy,
    EventRoutes,
    Expeditions,
    Mail,
    MultiplayerRoutes,
    Operators,
    Payments,
    Profile,
    Progression,
    Tower,
}

impl PostRoute {
    pub(super) async fn dispatch(
        self,
        ctx: PostContext<'_>,
    ) -> Result<Response<Full<Bytes>>, Infallible> {
        match self {
            Self::Bound(binding) => {
                let player = PlayerContext {
                    shard: ctx.state.handle_for(&ctx.uid),
                    uid: &ctx.uid,
                    now: ctx.clock.server_time_seconds(),
                    status: ctx.endpoint.status,
                };
                Ok(dtnext_contract::dispatch_bound!(binding, bindings, player, &ctx.body, bad_request))
            }
            Self::Account => account::dispatch(ctx).await,
            Self::BaseRoutes => base_routes::dispatch(ctx).await,
            Self::Combat => combat::dispatch(ctx).await,
            Self::ChallengeModes => challenge_modes::dispatch(ctx).await,
            Self::Crisis => crisis::dispatch(ctx).await,
            Self::Economy => economy::dispatch(ctx).await,
            Self::EventRoutes => event_routes::dispatch(ctx).await,
            Self::Expeditions => expeditions::dispatch(ctx).await,
            Self::Mail => mail::dispatch(ctx).await,
            Self::MultiplayerRoutes => multiplayer_routes::dispatch(ctx).await,
            Self::Operators => operators::dispatch(ctx).await,
            Self::Payments => payments::dispatch(ctx).await,
            Self::Profile => profile::dispatch(ctx).await,
            Self::Progression => progression::dispatch(ctx).await,
            Self::Tower => tower::dispatch(ctx).await,
        }
    }
}

pub(super) fn classify(handler: Handler) -> Route {
    use Route::{Post, Read};

    match handler {
        Handler::Bound(binding) => Post(PostRoute::Bound(binding)),
        Handler::Login
        | Handler::CaptchaRegister
        | Handler::UserAuth
        | Handler::UserLogin
        | Handler::UserAuthenticateIdentity
        | Handler::UserCheckIdCard
        | Handler::UserUpdateAgreement
        | Handler::UserSendSmsCode
        | Handler::UserLoginBySmsCode
        | Handler::UserChangePassword
        | Handler::UserChangePhone
        | Handler::UserChangePhoneCheck
        | Handler::UserRegister
        | Handler::UserGuestLogin
        | Handler::SyncData
        | Handler::SyncStatus
        | Handler::SyncPushMessage
        | Handler::OnlinePing
        | Handler::OnlineLoginout
        | Handler::AdminCheat
        | Handler::AdminGetVersion => Post(PostRoute::Account),
        Handler::SendClue
        | Handler::SendClueAuto
        | Handler::StartInfoShare
        | Handler::GetClueFriendList
        | Handler::GetInfoShareReward
        | Handler::GetInfoShareVisitorsNum
        | Handler::GetRecentVisitors
        | Handler::VisitBuilding
        | Handler::SendEmoji
        | Handler::GetFriendList
        | Handler::GetFriendAndRequestSendList
        | Handler::GetFriendRequestList
        | Handler::SendFriendRequest
        | Handler::ProcessFriendRequest
        | Handler::DeleteFriend
        | Handler::SetFriendAlias
        | Handler::SetStarFriendList
        | Handler::SearchPlayer
        | Handler::GetSortListInfo
        | Handler::ReceiveSocialPoint
        | Handler::SetAssistCharList
        | Handler::SetCardShowMedal
        | Handler::BusinessCardEditNameCard
        | Handler::GetNameCardWithStatus
        | Handler::BusinessCardGetOtherPlayerNameCard
        | Handler::QuestGetAssistList
        | Handler::BuildingSync
        | Handler::SettleManufacture
        | Handler::ChangeManufactureSolution
        | Handler::AccelerateSolution
        | Handler::SettleRecycleRoom
        | Handler::BoostRecycleRoom
        | Handler::SettleSale
        | Handler::DeliveryOrder
        | Handler::DeliveryBatchOrder
        | Handler::AccelerateOrder
        | Handler::ChangeStrategy
        | Handler::ChangeSaleSolution
        | Handler::DeleteOrder
        | Handler::BuildRoom
        | Handler::UpgradeRoom
        | Handler::CompleteUpgradeRoom
        | Handler::DegradeRoom
        | Handler::ChangeBgm
        | Handler::SetBuildingAssist
        | Handler::BuyLabor
        | Handler::SetPrivateDormOwner
        | Handler::CleanRoomSlot
        | Handler::GetDailyClue
        | Handler::ReceiveClueToStock
        | Handler::PutClueToTheBoard
        | Handler::PutClueToTheBoardAuto
        | Handler::TakeClueFromBoard
        | Handler::DeleteOwnClue
        | Handler::DeleteReceiveClue
        | Handler::GetClueBox
        | Handler::GetMeetingroomReward
        | Handler::GainIntimacy
        | Handler::GainAllIntimacy
        | Handler::GainAssistIntimacy
        | Handler::ConfirmPrivateDormIntimacy
        | Handler::GetAssistReport
        | Handler::GetThumbnailUrl
        | Handler::UpgradeDiyLevel
        | Handler::WorkshopDecomposition
        | Handler::ChangePresetName
        | Handler::SaveDiyPresetSolution
        | Handler::ChangeDiySolution
        | Handler::EditLockQueue
        | Handler::UpgradeSpecialization
        | Handler::CompleteUpgradeSpecialization
        | Handler::ConfirmMessageBoardReward
        | Handler::GetMessageBoardContent
        | Handler::GetOthersMessageBoardContent
        | Handler::WorkshopSynthesis
        | Handler::AssignChar
        | Handler::BatchChangeWorkChar
        | Handler::BatchRestChar
        | Handler::UseOnePresetQueue
        | Handler::AddPresetQueue
        | Handler::DeletePresetQueue
        | Handler::EditPresetQueue => Post(PostRoute::BaseRoutes),
        Handler::QuestBattleStart
        | Handler::Act25sideBattleStart
        | Handler::QuestBattleContinue
        | Handler::QuestBattleFinish
        | Handler::Act25sideBattleFinish
        | Handler::CharBuildAddonBattleStart
        | Handler::CharBuildAddonBattleFinish
        | Handler::QuestGetBattleReplay
        | Handler::QuestSaveBattleReplay
        | Handler::CampaignV2BattleStart
        | Handler::CampaignV2BattleFinish
        | Handler::TrainingGroundBattleStart
        | Handler::TrainingGroundBattleFinish
        | Handler::BattleSweep => Post(PostRoute::Combat),
        Handler::CrisisGetInfo
        | Handler::CrisisBattleStart
        | Handler::CrisisBattleFinish
        | Handler::CrisisChallengeRewardTask
        | Handler::CrisisChallengeRewardPoint
        | Handler::CrisisChallengeRewardAll
        | Handler::CrisisGetGoodList
        | Handler::CrisisBuyGoods
        | Handler::CrisisGetAllItems
        | Handler::CrisisUnlockMapRank
        | Handler::CrisisUnlockRune
        | Handler::CrisisV2GetInfo
        | Handler::CrisisV2BattleStart
        | Handler::CrisisV2BattleFinish
        | Handler::CrisisV2GetSnapshot
        | Handler::CrisisV2GetGoodList
        | Handler::CrisisV2ConfirmMissions
        | Handler::CrisisV2BuyGood => Post(PostRoute::Crisis),
        Handler::VecBreakV2GetSeasonRecord
        | Handler::RuneBattleStart
        | Handler::RuneBattleFinish
        | Handler::VecBreakOriginalSetDefend
        | Handler::VecBreakOriginalBattleStart
        | Handler::VecBreakOriginalBattleFinish
        | Handler::VecBreakV2ChangeBuffList
        | Handler::VecBreakV2SetDefend
        | Handler::VecBreakV2DefendStart
        | Handler::VecBreakV2DefendFinish
        | Handler::VecBreakV2BattleStart
        | Handler::VecBreakV2BattleFinish
        | Handler::RecalRuneBattleStart
        | Handler::RecalRuneBattleFinish
        | Handler::RecalRuneGainSeasonReward => Post(PostRoute::ChallengeModes),
        Handler::ReslockLockInventory
        | Handler::ReslockUnlockInventory
        | Handler::ReslockLockConsumable
        | Handler::ReslockUnlockConsumable
        | Handler::ShopLowGoodList
        | Handler::ShopHighGoodList
        | Handler::ShopClassicGoodList
        | Handler::ShopExtraGoodList
        | Handler::ShopLmtgsGoodList
        | Handler::ShopEpgsGoodList
        | Handler::ShopRepGoodList
        | Handler::ShopSkinGoodList
        | Handler::ShopCashGoodList
        | Handler::ShopGpGoodList
        | Handler::ShopFurniGoodList
        | Handler::ShopSocialGoodList
        | Handler::ShopVoucherSkinGoodList
        | Handler::ShopGoodPurchaseState
        | Handler::ShopCashPurchaseResult
        | Handler::ShopCheckForbidden
        | Handler::ShopBuyLowGood
        | Handler::ShopBuyHighGood
        | Handler::ShopBuyClassicGood
        | Handler::ShopBuyExtraGood
        | Handler::ShopBuyLmtgsGood
        | Handler::ShopBuyEpgsGood
        | Handler::ShopBuyRepGood
        | Handler::ShopBuySocialGood
        | Handler::ShopBuyCashGood
        | Handler::ShopBuyFurniGood
        | Handler::ShopBuyFurniGroup
        | Handler::ShopBuySkinGood
        | Handler::ShopBuyGachaSkinGood
        | Handler::ShopBuyGpGood
        | Handler::ShopBuyGpGoodWithTicket
        | Handler::ShopDecomposePotentialItem
        | Handler::ShopDecomposeClassicPotentialItem
        | Handler::ShopUseVoucherSkin
        | Handler::AdvancedGacha
        | Handler::TenAdvancedGacha
        | Handler::GetPoolDetail
        | Handler::ChoosePoolUp
        | Handler::GetFreeChar
        | Handler::TemplateShopGetGoodList
        | Handler::TemplateShopBuyGood
        | Handler::GetVoucherDetail
        | Handler::GetCharGachaVoucherDetail
        | Handler::GetMaterialVoucherDetail
        | Handler::VoucherGacha
        | Handler::UseCharGachaVoucher
        | Handler::UseMaterialVoucher
        | Handler::UseFullPotentialItem
        | Handler::UseOptionVoucher
        | Handler::SyncNormalGacha
        | Handler::FinishNormalGacha
        | Handler::NormalGacha
        | Handler::BoostNormalGacha
        | Handler::CancelNormalGacha
        | Handler::BuyRecruitSlot
        | Handler::RefreshTags => Post(PostRoute::Economy),
        Handler::DefaultActivityShopInfo
        | Handler::DefaultActivityExchangeShop
        | Handler::TypeAct9d0ReadNews
        | Handler::Act24sideAlchemy
        | Handler::Act24sideBattleFinish
        | Handler::Act24sideBattleStart
        | Handler::Act24sideEat
        | Handler::Act24sideGetHuntCollectRewards
        | Handler::Act24sideSetTool
        | Handler::Act13sideClearFlag
        | Handler::Act13sideDailyMissionAccept
        | Handler::Act13sideDailyMissionCancel
        | Handler::Act13sideDailyMissionCommit
        | Handler::Act13sideDailyMissionRandom
        | Handler::Act13sideDailyMissionReplace
        | Handler::Act13sideLongMissionCommit
        | Handler::Act13sideLongMissionCommitBatch
        | Handler::DeepSeaPlace
        | Handler::DeepSeaNode
        | Handler::DeepSeaStory
        | Handler::DeepSeaTreasure
        | Handler::DeepSeaTechTreeUnlock
        | Handler::DeepSeaTechTreeActive
        | Handler::DeepSeaChoice
        | Handler::DeepSeaEvent
        | Handler::DeepSeaBranch
        | Handler::Act20sideBattleCar
        | Handler::Act20sideExhibitionCar
        | Handler::Act20sideJudge
        | Handler::Act20sidePick
        | Handler::Act20sideClaimPacks
        | Handler::Act20sideRecycle
        | Handler::Act20sideCompetitionStart
        | Handler::Act20sideCompetitionFinish
        | Handler::Act20sideRetroCompetitionStart
        | Handler::Act20sideRetroCompetitionFinish
        | Handler::SiracusaMapAvgItemCardGain
        | Handler::SiracusaMapAvgOptionSelect
        | Handler::SiracusaMapAvgTaskFinish
        | Handler::SiracusaMapCardSelect
        | Handler::SiracusaMapOperaCommentLike
        | Handler::SiracusaMapTaskRingGainReward
        | activities::side::handlers!()
        | Handler::Act3d0SelectFaction
        | Handler::Act3d0GetGachaInfo
        | Handler::Act3d0GetMilestoneReward
        | Handler::Act3d0Gacha
        | Handler::Act5d0GetReward
        | Handler::Act5d1GetInfo
        | Handler::Act5d1GetGoodsList
        | Handler::Act5d1BuyRune
        | Handler::Act5d1BuyGoods
        | Handler::StoryCollectionLegacyGetReward
        | Handler::StoryCollectionLegacyUnlockStory
        | Handler::StoryCollectionLegacyFinishStory
        | Handler::ArkOdcBattleStart
        | Handler::ArkOdcBattleFinish
        | Handler::ArkOdcSavePosition
        | Handler::ArkOdcTriggerInteraction
        | Handler::ArkOdcRestart
        | Handler::Act36sideConfirmDexNavReward
        | Handler::FireworkChangeAnimal
        | Handler::FireworkSavePlateSlots
        | Handler::Act46sideStartGame
        | Handler::Act46sideMove
        | Handler::Act46sideMining
        | Handler::Act46sideEndRound
        | Handler::Act46sideSettleGame
        | Handler::Act55sideSettleGame
        | Handler::UserCheckIn
        | Handler::UserRecvLongTermCheckInReward
        | Handler::ActivityGetChainLogInReward
        | Handler::ActivityGetChainLogInFinalRewards
        | Handler::BackflowV2GetShowDetail
        | Handler::BackflowV2GetDisposableReward
        | Handler::BackflowV2GetSignInReward
        | Handler::BackflowV2GetMissionReward
        | Handler::BackflowV2AutoGetReward
        | Handler::BackflowV2GetPointReward
        | Handler::BackflowClaim
        | Handler::ActivityGetOpenServerCheckInReward
        | Handler::ActivityCheckin
        | Handler::ActivityFloatParadeRaffle
        | Handler::TemplateTrapSetTrapSquad
        | Handler::PerformanceStoryStartStory
        | Handler::SurveyStartSurvey
        | Handler::AprilFoolAct3BattleStart
        | Handler::AprilFoolAct3BattleFinish
        | Handler::AprilFoolAct4BattleStart
        | Handler::AprilFoolAct4BattleFinish
        | Handler::AprilFoolAct5BattleStart
        | Handler::AprilFoolAct5BattleFinish
        | Handler::AprilFoolAct6BattleStart
        | Handler::AprilFoolAct6BattleFinish
        | Handler::AprilFoolAct7BattleStart
        | Handler::AprilFoolAct7BattleFinish
        | Handler::AprilFoolAct6RecvReward
        | Handler::AprilFoolAct4LiveSettle
        | Handler::AprilFoolAct4RecvMission
        | Handler::ActivityTryGetCharmFirstReward
        | Handler::ActivityRecycleCharms
        | Handler::CharmSetSquad
        | Handler::ActivityArcadeBattleStart
        | Handler::ActivityArcadeBattleFinish
        | Handler::ActivityRewardMilestone
        | Handler::ActivityRewardAllMilestone
        | Handler::ActDpBattleStart
        | Handler::ActDpBattleFinish
        | Handler::Act12d6CreateGame
        | Handler::Act12d6GiveUpGame
        | Handler::Act12d6FinishGame
        | Handler::Act12d6UpgradeOutBuff
        | Handler::Act12d6MilestoneReward
        | Handler::Act12d6MilestoneRewardTryBest
        | Handler::Act12d6ChooseInitialRelic
        | Handler::Act12d6ChooseInitialScene
        | Handler::Act12d6ChooseInitialRecruit
        | Handler::Act12d6MoveTo
        | Handler::Act12d6FinishNode
        | Handler::Act12d6BuyGoods
        | Handler::Act12d6SelectReward
        | Handler::Act12d6SelectChoice
        | Handler::Act12d6ActivateTicket
        | Handler::Act12d6RecruitChar
        | Handler::Act12d6UpgradeChar
        | Handler::Act12d6BattleStart
        | Handler::Act12d6BattleEnd
        | Handler::Act42d0BattleStart
        | Handler::Act42d0BattleFinish
        | Handler::Act42d0ChallengeStart
        | Handler::Act42d0ChallengeFinish
        | Handler::Act42d0RecvMilestone
        | Handler::BossRushBattleStart
        | Handler::BossRushBattleFinish
        | Handler::BossRushRelicSelect
        | Handler::BossRushRelicUpgrade
        | Handler::MainlineBpRewardMilestone
        | Handler::MainlineBpRewardAll
        | Handler::MainlineBpRewardInf
        | Handler::HalfidleBattleStart
        | Handler::HalfidleBattleFinish
        | Handler::HalfidleRefreshProduct
        | Handler::HalfidleHarvest
        | Handler::HalfidleUnlockTech
        | Handler::HalfidleRecruitNormal
        | Handler::HalfidleRecruitDirect
        | Handler::HalfidleUpgradeChar
        | Handler::HalfidleUpgradeSkill
        | Handler::HalfidleEvolveChar
        | Handler::HalfidleReplaceRate
        | Handler::HalfidleSetAssistChar => Post(PostRoute::EventRoutes),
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
        | Handler::SandboxV2UnlockTech
        | Handler::SandboxV3BattleFinish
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
        | Handler::SandboxV3UnlockTech
        | Handler::Rlv2CreateGame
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
        | Handler::Rlv2GridZoneReadStepZero => Post(PostRoute::Expeditions),
        Handler::GetMetaInfoList
        | Handler::ListMailBox
        | Handler::ReceiveMail
        | Handler::ReceiveAllMail
        | Handler::RemoveAllReceivedMail
        | Handler::MailCollectionGetList => Post(PostRoute::Mail),
        Handler::EnemyDuelSingleBattleStart
        | Handler::EnemyDuelSingleBattleFinish
        | Handler::EnemyDuelStartMatch
        | Handler::EnemyDuelQueryMatch
        | Handler::EnemyDuelCreateTeam
        | Handler::EnemyDuelJoinTeam
        | Handler::EnemyDuelMultiBattleStart
        | Handler::EnemyDuelMultiBattleFinish
        | Handler::MultiplayCopySquad
        | Handler::MultiplaySquadFormation
        | Handler::MultiplaySetSquadName
        | Handler::MultiplayCreateTeam
        | Handler::MultiplayJoinTeam
        | Handler::MultiplayGetFriendTeamList
        | Handler::MultiplayStartMatch
        | Handler::MultiplayQueryMatch
        | Handler::MultiplayBattleStart
        | Handler::MultiplayBattleFinish
        | Handler::MultiplayGetForbiddenStatus
        | Handler::MultiplayUploadClientLog
        | Handler::MultiplayVerify2GetInfo
        | Handler::MultiplayVerify2SetSquads
        | Handler::MultiplayVerify2CreateTeam
        | Handler::MultiplayVerify2JoinTeam
        | Handler::MultiplayVerify2StartMatch
        | Handler::MultiplayVerify2QueryMatch
        | Handler::MultiplayVerify2BattleStart
        | Handler::MultiplayVerify2BattleFinish
        | Handler::MultiplayVerify2GuideBattleStart
        | Handler::MultiplayVerify2GuideBattleFinish
        | Handler::MultiplayVerify2Report
        | Handler::MultiplayV3GetInfo
        | Handler::MultiplayV3SetSquads
        | Handler::MultiplayV3SetBuff
        | Handler::MultiplayV3UnlockBuff
        | Handler::MultiplayV3ChangeTitle
        | Handler::MultiplayV3ChangePhoto
        | Handler::MultiplayV3CommitAlbum
        | Handler::MultiplayV3CreateTeam
        | Handler::MultiplayV3JoinTeam
        | Handler::MultiplayV3StartMatch
        | Handler::MultiplayV3QueryMatch
        | Handler::MultiplayV3BattleStart
        | Handler::MultiplayV3BattleFinish
        | Handler::MultiplayV3GuideBattleStart
        | Handler::MultiplayV3GuideBattleFinish
        | Handler::MultiplayV3Report
        | Handler::MultiplayV3SettleLike
        | Handler::AutoChessSyncInfo
        | Handler::AutoChessSeasonSyncInfo
        | Handler::AutoChessQuitSingleGame
        | Handler::AutoChessSeasonReport
        | Handler::AutoChessCreateTeam
        | Handler::AutoChessJoinTeam
        | Handler::AutoChessStartMatch
        | Handler::AutoChessQueryMatch
        | Handler::AutoChessGetSceneInfo
        | Handler::AutoChessQuitGame
        | Handler::AutoChessSetChessPoolDeploy
        | Handler::AutoChessSetChessPoolDiyChar
        | Handler::AutoChessGetFriendCharAssistList
        | Handler::AutoChessSetChessPoolAssist
        | Handler::AutoChessRemoveChessPoolChar
        | Handler::AutoChessStartGuideBattle
        | Handler::AutoChessFinishGuideBattle
        | Handler::AutoChessMultiBattleStart
        | Handler::AutoChessMultiBattleFinish
        | Handler::AutoChessSettleGame
        | Handler::AutoChessSettleLike
        | Handler::AutoChessGetGoodList
        | Handler::AutoChessBuyGood
        | Handler::AutoChessRecvAccumulativePrize
        | Handler::AutoChessChooseSkin
        | Handler::AutoChessChooseSkinVoice
        | Handler::AutoChessVerify1BattleStart
        | Handler::AutoChessVerify1BattleFinish
        | Handler::AutoChessVerify1RemoveChessPoolChar
        | Handler::AutoChessVerify1SetChessPoolDeploy
        | Handler::AutoChessVerify1SetChessPoolDiyChar
        | Handler::AutoChessVerify1ChooseBand
        | Handler::AutoChessVerify1SettleGame
        | Handler::AutoChessVerify1StartGame
        | Handler::AutoChessVerify1SyncChessPool
        | Handler::AutoChessVerify1SetChessPoolAssist
        | Handler::AutoChessVerify1GetFriendCharAssistList
        | Handler::AutoChessVerify1ChooseTalent
        | Handler::AutoChessVerify1Buy
        | Handler::AutoChessVerify1Sale
        | Handler::AutoChessVerify1FreezeStore
        | Handler::AutoChessVerify1RefreshStore
        | Handler::AutoChessVerify1UpdateStore
        | Handler::AutoChessVerify1WearEquipment
        | Handler::AutoChessVerify1UseSpell
        | Handler::AutoChessVerify1RoundBattleStart
        | Handler::AutoChessVerify1RoundBattleFinish
        | Handler::ArkhubEnterHall
        | Handler::ArkhubSyncInfo
        | Handler::ArkhubGetFriendUidList
        | Handler::ArkhubSetSecretary
        | Handler::ArkhubSetSquad
        | Handler::ArkhubSavePixelArt
        | Handler::ArkhubGetPixelArt
        | Handler::ArkhubReport
        | Handler::ArkhubReviewPixelArt
        | Handler::TeamQuestRefreshInfo
        | Handler::TeamQuestConfirmMissionList
        | Handler::TeamQuestJoinTeam
        | Handler::TeamQuestLeaveTeam
        | Handler::InviteRefreshList
        | Handler::InviteSend
        | Handler::InviteProcess
        | Handler::InviteSwitchAccept
        | Handler::InterlockMilestone
        | Handler::InterlockMilestoneBatch
        | Handler::InterlockRefreshSquad
        | Handler::InterlockSetSquad
        | Handler::InterlockSetDefend
        | Handler::InterlockBattleStart
        | Handler::InterlockBattleFinish
        | Handler::InterlockFinalBattleStart
        | Handler::InterlockFinalBattleFinish
        | Handler::ActivityFootballBattleStart
        | Handler::ActivityFootballBattleFinish => Post(PostRoute::MultiplayerRoutes),
        Handler::SetDefaultSkill
        | Handler::UpgradeSkill
        | Handler::ChangeCharSkin
        | Handler::ChangeCharTemplate
        | Handler::ChangeSkinSpState
        | Handler::BoostPotential
        | Handler::SetCharVoiceLan
        | Handler::BatchSetCharVoiceLan
        | Handler::ChangeMarkStar
        | Handler::UpgradeChar
        | Handler::EvolveChar
        | Handler::EvolveCharUseItem
        | Handler::UpgradeCharLevelMaxUseItem
        | Handler::UpgradeSpecializedSkillUseItem
        | Handler::SetEquipment
        | Handler::UnlockEquipment
        | Handler::UpgradeEquipment
        | Handler::TroopUnlockSpecialOperatorNode
        | Handler::TroopPinSpecialOperator
        | Handler::LockChar
        | Handler::SellChar
        | Handler::CharBuildGetSpCharMissionReward
        | Handler::CharBuildAddonStoryUnlock
        | Handler::CharBuildUpgradeSpecialization
        | Handler::CharBuildCompleteUpgradeSpecialization => Post(PostRoute::Operators),
        Handler::PayExternalCreate
        | Handler::PayExternalStatus
        | Handler::PayExternalNotifyWechat
        | Handler::PayExternalNotifyAlipay
        | Handler::PayGetUnconfirmedOrderIdList
        | Handler::PayCreateOrder
        | Handler::PayConfirmOrder
        | Handler::PayCreateOrderAppstore
        | Handler::PayConfirmOrderAppstore
        | Handler::PayConfirmOrderAppstoreNew => Post(PostRoute::Payments),
        Handler::UseItem
        | Handler::ChangeSecretary
        | Handler::ChangeAvatar
        | Handler::ChangeResume
        | Handler::BindNickName
        | Handler::UseRenameCard
        | Handler::BuyAp
        | Handler::ExchangeDiamondShard
        | Handler::UseItems
        | Handler::HomeThemeChange
        | Handler::SetBackground
        | Handler::BindBirthday
        | Handler::SetFriendPrivate
        | Handler::SetLowPower
        | Handler::NpcAudioChangeLan
        | Handler::CharRotationSetCurrent
        | Handler::CharRotationSetPresetRandom
        | Handler::CharRotationCreatePreset
        | Handler::CharRotationDeletePreset
        | Handler::CharRotationUpdatePreset
        | Handler::UserReceiveTeamCollectionReward
        | Handler::GalleryGetFirstRewards
        | Handler::GalleryChangeMagazineSquad
        | Handler::GallerySaveDiyMagazineV1
        | Handler::GallerySaveDiyMagazineV2
        | Handler::GalleryGetThumbnailUrl
        | Handler::GalleryGetCollectionRewards => Post(PostRoute::Profile),
        Handler::ConfirmShareMission
        | Handler::QuestSquadFormation
        | Handler::QuestChangeSquadName
        | Handler::QuestUnlockStageFog
        | Handler::QuestUnlockHideStage
        | Handler::QuestFinishStoryStage
        | Handler::QuestGetCowLevelReward
        | Handler::QuestGetMainlineRecordRewards
        | Handler::QuestGetMainlineCache
        | Handler::QuestEditStageSixStarTag
        | Handler::QuestConfirmSixStarReward
        | Handler::MedalRewardMedal
        | Handler::MedalSetCustomData
        | Handler::CgGetCollection
        | Handler::CgAddCollection
        | Handler::CgRemoveCollection
        | Handler::MainlineClueUnlock
        | Handler::MainlineClueRead
        | Handler::MainlineClueRewards
        | Handler::StoryreviewMarkAcceKnown
        | Handler::StoryreviewReadStory
        | Handler::StoryreviewUnlockStoryByCoin
        | Handler::StoryreviewRewardGroup
        | Handler::StoryreviewTrailReward
        | Handler::StoryFinishStory
        | Handler::FifthAnnivArchiveEnter
        | Handler::FifthAnnivArchiveClaim
        | Handler::FifthAnnivExploreSingle
        | Handler::FifthAnnivExploreAll
        | Handler::FifthAnnivExploreInit
        | Handler::FifthAnnivExploreEvent
        | Handler::FifthAnnivExploreTarget
        | Handler::FifthAnnivExplorePass
        | Handler::FifthAnnivExploreSettle
        | Handler::FifthAnnivExploreGiveUp
        | Handler::GetBreakReward
        | Handler::GetExMissionReward
        | Handler::ActivityConfirmMission
        | Handler::ActivityConfirmMissionGroup
        | Handler::ActivityConfirmMissionList
        | Handler::ActivityGetCollectionReward
        | Handler::ConfirmMission
        | Handler::ConfirmMissionList
        | Handler::AutoConfirmMissions
        | Handler::ConfirmMissionGroup
        | Handler::ConfirmMultiGroupMissionList
        | Handler::ExchangeMissionRewards
        | Handler::RetroUnlockBlock
        | Handler::RetroTrailReward
        | Handler::RetroPassReward => Post(PostRoute::Progression),
        Handler::TowerCreateGame
        | Handler::TowerInitGodCard
        | Handler::TowerInitGame
        | Handler::TowerInitCard
        | Handler::TowerBattleStart
        | Handler::TowerBattleFinish
        | Handler::TowerHalftimeRecruit
        | Handler::TowerRecruteSubGodCard
        | Handler::TowerSettleGame
        | Handler::TowerLayerReward
        | Handler::TowerSeasonMissonsAward
        | Handler::TowerSweepGame => Post(PostRoute::Tower),
        Handler::ServerTime => Read(read_routes::ReadRoute::ServerTime),
        Handler::ServerTimeAuth => Read(read_routes::ReadRoute::ServerTimeAuth),
        Handler::GalleryThumbnail => Read(read_routes::ReadRoute::GalleryThumbnail),
        Handler::ArkhubPixel => Read(read_routes::ReadRoute::ArkhubPixel),
    }
}
