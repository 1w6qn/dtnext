# 已实现路由清单（329 条，按家族分组；全部已审计）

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

## charBuild (24)

- /charBuild/addonStage/battleFinish
- /charBuild/addonStage/battleStart
- /charBuild/addonStory/unlock
- /charBuild/batchSetCharVoiceLan
- /charBuild/boostPotential
- /charBuild/changeCharSkin
- /charBuild/changeCharTemplate
- /charBuild/changeSkinSpState
- /charBuild/completeUpgradeSpecialization
- /charBuild/evolveChar
- /charBuild/evolveCharUseItem
- /charBuild/getSpCharMissionReward
- /charBuild/lockChar
- /charBuild/sellChar
- /charBuild/setCharVoiceLan
- /charBuild/setDefaultSkill
- /charBuild/setEquipment
- /charBuild/unlockEquipment
- /charBuild/upgradeChar
- /charBuild/upgradeCharLevelMaxUseItem
- /charBuild/upgradeEquipment
- /charBuild/upgradeSkill
- /charBuild/upgradeSpecialization
- /charBuild/upgradeSpecializedSkillUseItem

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

## mail (5)

- /mail/getMetaInfoList
- /mail/listMailBox
- /mail/receiveAllMail
- /mail/receiveMail
- /mail/removeAllReceivedMail

## storyreview (5) — 已审：2 OK / 3 WEAK（见 [storyreview.md](storyreview.md)）

- /storyreview/markStoryAcceKnown
- /storyreview/readStory
- /storyreview/rewardGroup
- /storyreview/trailReward
- /storyreview/unlockStoryByCoin

## campaignV2 (5)

- /campaignV2/battleFinish
- /campaignV2/battleStart
- /campaignV2/battleSweep
- /campaignV2/getBreakReward
- /campaignV2/getExMissionReward

## account (4)

- /account/login
- /account/syncData
- /account/syncPushMessage
- /account/syncStatus

## charRotation (4)

- /charRotation/createPreset
- /charRotation/deletePreset
- /charRotation/setCurrent
- /charRotation/updatePreset

## reslock (4) — 已审：2 OK / 2 WEAK（见 [misc.md](misc.md)）

- /reslock/lockConsumable
- /reslock/lockInventory
- /reslock/unlockConsumable
- /reslock/unlockInventory

## invite (4)

- /invite/processInvite
- /invite/refreshInviteList
- /invite/sendInvite
- /invite/switchInviteAccept

## retro (3) — 已审：1 OK / 2 WEAK（见 [gapaudit.md](gapaudit.md)）

- /retro/getRetroPassReward
- /retro/getRetroTrailReward
- /retro/unlockRetroBlock

## rlv2 (19) — 已审：3 OK / 16 WEAK（见 [rlv2.md](rlv2.md)）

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
- /rlv2/buyGoods
- /rlv2/leaveShop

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

## businessCard (2)

- /businessCard/editNameCard
- /businessCard/getOtherPlayerNameCard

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

## general (1)

- /general/v1/server_time

## char (1) — 已审：1 OK（见 [gapaudit.md](gapaudit.md)）

- /char/changeMarkStar

## homeTheme (1)

- /homeTheme/change

## background (1)

- /background/setBackground

## setting (1)

- /setting/perf/setLowPower

## npcAudio (1)

- /npcAudio/changeLan

## story (1)

- /story/finishStory

## mailCollection (1)

- /mailCollection/getList

## templateTrap (1) — 已审：1 OK（见 [misc.md](misc.md)）

- /templateTrap/setTrapSquad

## performanceStory (1) — 已审：1 OK（见 [misc.md](misc.md)）

- /performanceStory/startStory

## survey (1) — 已审：0 OK / 1 WEAK（见 [misc.md](misc.md)）

- /survey/startSurvey

## vecBreakV2 (1)

- /vecBreakV2/getSeasonRecord

## captcha (1)

- /captcha/v1/register

