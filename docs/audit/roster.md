# 已实现路由清单（333 条，按家族分组；全部已审计）

来源：contracts/endpoints.json 中 state=implemented 的条目。

## building (63)

- /building/accelerateOrder
- /building/accelerateSolution
- /building/addPresetQueue
- /building/assignChar
- /building/batchChangeWorkChar
- /building/batchRestChar
- /building/buildRoom
- /building/buyLabor
- /building/changeBGM
- /building/changeDiySolution
- /building/changeManufactureSolution
- /building/changePresetName
- /building/changeSaleSolution
- /building/changeStrategy
- /building/cleanRoomSlot
- /building/completeUpgradeRoom
- /building/completeUpgradeSpecialization
- /building/confirmMessageBoardReward
- /building/confirmPrivateDormIntimacy
- /building/degradeRoom
- /building/deleteOrder
- /building/deleteOwnClue
- /building/deletePresetQueue
- /building/deleteReceiveClue
- /building/deliveryBatchOrder
- /building/deliveryOrder
- /building/editLockQueue
- /building/editPresetQueue
- /building/gainAllIntimacy
- /building/gainAssistIntimacy
- /building/gainIntimacy
- /building/getAssistReport
- /building/getClueBox
- /building/getClueFriendList
- /building/getDailyClue
- /building/getInfoShareReward
- /building/getInfoShareVisitorsNum
- /building/getMeetingroomReward
- /building/getMessageBoardContent
- /building/getOthersMessageBoardContent
- /building/getRecentVisitors
- /building/getThumbnailUrl
- /building/putClueToTheBoard
- /building/putClueToTheBoardAuto
- /building/receiveClueToStock
- /building/saveDiyPresetSolution
- /building/sendClue
- /building/sendClueAuto
- /building/sendEmoji
- /building/setBuildingAssist
- /building/setPrivateDormOwner
- /building/settleManufacture
- /building/settleSale
- /building/startInfoShare
- /building/sync
- /building/takeClueFromBoard
- /building/upgradeDiyLevel
- /building/upgradeRoom
- /building/upgradeSpecialization
- /building/useOnePresetQueue
- /building/visitBuilding
- /building/workshopDecomposition
- /building/workshopSynthesis

## shop (34)

- /shop/buyCashGood
- /shop/buyClassicGood
- /shop/buyEPGSGood
- /shop/buyExtraGood
- /shop/buyFurniGood
- /shop/buyFurniGroup
- /shop/buyGPGood
- /shop/buyGPGoodWithTicket
- /shop/buyGachaSkinGood
- /shop/buyHighGood
- /shop/buyLMTGSGood
- /shop/buyLowGood
- /shop/buyRepGood
- /shop/buySkinGood
- /shop/buySocialGood
- /shop/checkForbidden
- /shop/decomposeClassicPotentialItem
- /shop/decomposePotentialItem
- /shop/getCashGoodList
- /shop/getCashGoodPurchaseResult
- /shop/getClassicGoodList
- /shop/getEPGSGoodList
- /shop/getExtraGoodList
- /shop/getFurniGoodList
- /shop/getGPGoodList
- /shop/getGoodPurchaseState
- /shop/getHighGoodList
- /shop/getLMTGSGoodList
- /shop/getLowGoodList
- /shop/getRepGoodList
- /shop/getSkinGoodList
- /shop/getSocialGoodList
- /shop/getVoucherSkinGoodList
- /shop/useVoucherSkin

## charBuild (24) — [x] 已完成逐域复核（2026-11-16，见 [报告](charBuild-2026-11-16.md)）

- [x] /charBuild/addonStage/battleFinish
- [x] /charBuild/addonStage/battleStart
- [x] /charBuild/addonStory/unlock
- [x] /charBuild/batchSetCharVoiceLan
- [x] /charBuild/boostPotential
- [x] /charBuild/changeCharSkin
- [x] /charBuild/changeCharTemplate
- [x] /charBuild/changeSkinSpState
- [x] /charBuild/completeUpgradeSpecialization
- [x] /charBuild/evolveChar
- [x] /charBuild/evolveCharUseItem
- [x] /charBuild/getSpCharMissionReward
- [x] /charBuild/lockChar
- [x] /charBuild/sellChar
- [x] /charBuild/setCharVoiceLan
- [x] /charBuild/setDefaultSkill
- [x] /charBuild/setEquipment
- [x] /charBuild/unlockEquipment
- [x] /charBuild/upgradeChar
- [x] /charBuild/upgradeCharLevelMaxUseItem
- [x] /charBuild/upgradeEquipment
- [x] /charBuild/upgradeSkill
- [x] /charBuild/upgradeSpecialization
- [x] /charBuild/upgradeSpecializedSkillUseItem

## user (23)

- /user/auth
- /user/authenticateUserIdentity
- /user/bindNickName
- /user/buyAp
- /user/changeAvatar
- /user/changePassword
- /user/changePhone
- /user/changePhoneCheck
- /user/changeResume
- /user/changeSecretary
- /user/checkIdCard
- /user/checkIn
- /user/exchangeDiamondShard
- /user/login
- /user/loginBySmsCode
- /user/receiveTeamCollectionReward
- /user/register
- /user/sendSmsCode
- /user/updateAgreement
- /user/useItem
- /user/useItems
- /user/useRenameCard
- /user/v1/guestLogin

## social (13)

- /social/deleteFriend
- /social/getFriendAndRequestSendList
- /social/getFriendList
- /social/getFriendRequestList
- /social/getSortListInfo
- /social/processFriendRequest
- /social/receiveSocialPoint
- /social/searchPlayer
- /social/sendFriendRequest
- /social/setAssistCharList
- /social/setCardShowMedal
- /social/setFriendAlias
- /social/setStarFriendList

## quest (13)

- /quest/battleFinish
- /quest/battleStart
- /quest/changeSquadName
- /quest/finishStoryStage
- /quest/getAssistList
- /quest/getBattleReplay
- /quest/getCowLevelReward
- /quest/getMainlineCache
- /quest/getMainlineRecordRewards
- /quest/saveBattleReplay
- /quest/squadFormation
- /quest/unlockHideStage
- /quest/unlockStageFog

## activity (13)

- /activity/arcade/battleFinish
- /activity/arcade/battleStart
- /activity/football/battleFinish
- /activity/football/battleStart
- /activity/getChainLogInFinalRewards
- /activity/getChainLogInReward
- /activity/getOpenServerCheckInReward
- /activity/vecBreakV2/battleFinish
- /activity/vecBreakV2/battleStart
- /activity/vecBreakV2/changeBuffList
- /activity/vecBreakV2/defendBattleFinish
- /activity/vecBreakV2/defendBattleStart
- /activity/vecBreakV2/setDefend

## gacha (12)

- /gacha/advancedGacha
- /gacha/boostNormalGacha
- /gacha/buyRecruitSlot
- /gacha/cancelNormalGacha
- /gacha/choosePoolUp
- /gacha/finishNormalGacha
- /gacha/getFreeChar
- /gacha/getPoolDetail
- /gacha/normalGacha
- /gacha/refreshTags
- /gacha/syncNormalGacha
- /gacha/tenAdvancedGacha

## tower (12)

- /tower/battleFinish
- /tower/battleStart
- /tower/chooseSubGodCard
- /tower/createGame
- /tower/initCard
- /tower/initGame
- /tower/initGodCard
- /tower/layerReward
- /tower/recruit
- /tower/seasonMissonsAward
- /tower/settleGame
- /tower/sweepGame

## crisis (11)

- /crisis/battleFinish
- /crisis/battleStart
- /crisis/buyGoods
- /crisis/challengeRewardAll
- /crisis/challengeRewardPoint
- /crisis/challengeRewardTask
- /crisis/getAllItems
- /crisis/getGoodList
- /crisis/getInfo
- /crisis/unlockMapRank
- /crisis/unlockRune

## depot (8)

- /depot/getCharGachaVoucherDetail
- /depot/getMaterialVoucherDetail
- /depot/getVoucherDetail
- /depot/useCharGachaVoucher
- /depot/useFullPotentialItem
- /depot/useMaterialVoucher
- /depot/useOptionVoucher
- /depot/voucherGacha

## crisisV2 (7)

- /crisisV2/battleFinish
- /crisisV2/battleStart
- /crisisV2/buyGood
- /crisisV2/confirmMissions
- /crisisV2/getGoodList
- /crisisV2/getInfo
- /crisisV2/getSnapshot

## mission (6)

- /mission/autoConfirmMissions
- /mission/confirmMission
- /mission/confirmMissionGroup
- /mission/confirmMissionList
- /mission/confirmMultiGroupMissionList
- /mission/exchangeMissionRewards

## pay (6)

- /pay/confirmOrder
- /pay/confirmOrderAppstore
- /pay/confirmOrderAppstoreNew
- /pay/createOrder
- /pay/createOrderAppstore
- /pay/getUnconfirmedOrderIdList

## mail (5) — [x] 已完成逐域复核（2026-11-16，见 [报告](mail-2026-11-16.md)）

- [x] /mail/getMetaInfoList
- [x] /mail/listMailBox
- [x] /mail/receiveAllMail
- [x] /mail/receiveMail
- [x] /mail/removeAllReceivedMail

## storyreview (5) — [x] 已完成逐域复核（2026-11-16，见 [报告](setting-survey-story-2026-11-16.md)）

- [x] /storyreview/markStoryAcceKnown
- [x] /storyreview/readStory
- [x] /storyreview/rewardGroup
- [x] /storyreview/trailReward
- [x] /storyreview/unlockStoryByCoin

## campaignV2 (5) — 已完成（2026-11-16，见 [检查与实机验证报告](campaignV2-2026-11-16.md)）

- [x] /campaignV2/battleFinish
- [x] /campaignV2/battleStart
- [x] /campaignV2/battleSweep
- [x] /campaignV2/getBreakReward
- [x] /campaignV2/getExMissionReward

## account (4)

- /account/login
- /account/syncData
- /account/syncPushMessage
- /account/syncStatus

## charRotation (4) — 已完成（2026-11-16，见 [实机验证报告](charRotation-2026-11-16.md)）

- [x] /charRotation/createPreset
- [x] /charRotation/deletePreset
- [x] /charRotation/setCurrent
- [x] /charRotation/updatePreset

## reslock (4) — [x] 已完成逐域复核（2026-11-16，见 [报告](reslock-retro-2026-11-16.md)）

- [x] /reslock/lockConsumable
- [x] /reslock/lockInventory
- [x] /reslock/unlockConsumable
- [x] /reslock/unlockInventory

## invite (4)

- /invite/processInvite
- /invite/refreshInviteList
- /invite/sendInvite
- /invite/switchInviteAccept

## retro (3) — [x] 已完成逐域复核；播种／周补充及 pass 奖励仍有缺口（2026-11-16，见 [报告](reslock-retro-2026-11-16.md)）

- [x] /retro/getRetroPassReward（奖励数据源仍缺失，保留兼容空响应）
- [x] /retro/getRetroTrailReward
- [x] /retro/unlockRetroBlock

## rlv2 (23) — 已审：3 OK / 20 WEAK（见 [rlv2.md](rlv2.md)）

- /rlv2/createGame
- /rlv2/chooseInitialRelic
- /rlv2/chooseInitialRecruitSet
- /rlv2/giveUpGame
- /rlv2/finishEvent
- /rlv2/confirmPredict
- /rlv2/moveAndBattleStart
- /rlv2/battleFinish
- /rlv2/chooseBattleReward
- /rlv2/finishBattleReward
- /rlv2/moveTo
- /rlv2/selectChoice
- /rlv2/activeRecruitTicket
- /rlv2/recruitChar
- /rlv2/closeRecruitTicket
- /rlv2/diceChoice
- /rlv2/gameSettle
- /rlv2/shopBattleStart
- /rlv2/readEndingChange
- /rlv2/setPinned
- /rlv2/chooseInitialExploreTool
- /rlv2/confirmZoneReward
- /rlv2/rerollNode

## recalRune (3)

- /recalRune/battleFinish
- /recalRune/battleStart
- /recalRune/gainSeasonReward

## online (2)

- /online/v1/loginout
- /online/v1/ping

## medal (2)

- /medal/rewardMedal
- /medal/setCustomData

## businessCard (2) — 已完成（2026-11-16，见 [实机验证报告](businessCard-2026-11-16.md)）

- [x] /businessCard/editNameCard
- [x] /businessCard/getOtherPlayerNameCard

## admin (2) — 已审：0 OK / 2 WEAK（见 [misc.md](misc.md)）

- /admin/cheat
- /admin/getVersion

## templateShop (2)

- /templateShop/buyGood
- /templateShop/getGoodList

## trainingGround (2)

- /trainingGround/battleFinish
- /trainingGround/battleStart

## rune (2)

- /rune/battleFinish
- /rune/battleStart

## auth (1)

- /auth/general/v1/server_time

## general (1) — 已完成（2026-11-16，见 [实机验证报告](general-2026-11-16.md)）

- [x] /general/v1/server_time

## char (1) — [x] 已完成逐域复核（2026-11-16，见 [报告](char-2026-11-16.md)）

- [x] /char/changeMarkStar

## homeTheme (1) — 已完成（2026-11-16，见 [实机验证报告](homeTheme-2026-11-16.md)）

- [x] /homeTheme/change

## background (1) — 已完成（2026-11-16，见 [实机验证报告](background-2026-11-16.md)）

- [x] /background/setBackground

## setting (1) — [x] 已完成逐域复核（2026-11-16，见 [报告](setting-survey-story-2026-11-16.md)）

- [x] /setting/perf/setLowPower

## npcAudio (1) — 已完成（2026-11-16，见 [实机验证报告](npcAudio-2026-11-16.md)）

- [x] /npcAudio/changeLan

## story (1) — [x] 已完成逐域复核（2026-11-16，见 [报告](setting-survey-story-2026-11-16.md)）

- [x] /story/finishStory

## mailCollection (1) — [x] 已完成逐域复核（2026-11-16，见 [报告](mailCollection-2026-11-16.md)）

- [x] /mailCollection/getList

## templateTrap (1) — 已审：1 OK（见 [misc.md](misc.md)）

- /templateTrap/setTrapSquad

## performanceStory (1) — 已审：1 OK（见 [misc.md](misc.md)）

- /performanceStory/startStory

## survey (1) — [x] 已完成入口复核；外部问卷服务未配置（2026-11-16，见 [报告](setting-survey-story-2026-11-16.md)）

- [x] /survey/startSurvey（无可用 URL 时明确拒绝，不代表问卷服务已实现）

## vecBreakV2 (1)

- /vecBreakV2/getSeasonRecord

## captcha (1)

- /captcha/v1/register

