use super::*;
use dtnext_shard::Act5D1Action;

pub(super) async fn dispatch(ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        handler,
        clock,
        state,
        uid,
        body,
        endpoint,
        path,
        ..
    } = ctx;
    match handler {
        Handler::DefaultActivityShopInfo => {
            let Ok(req) = dtnext_contract::request::ActivityGetShopListRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DefaultActivityShopInfo {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                activity_id: req.activity_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::DefaultActivityExchangeShop => {
            let Ok(req) = dtnext_contract::request::ActivityFirstExchangeShopRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DefaultActivityExchangeShop {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                activity_id: req.activity_id,
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TypeAct9d0ReadNews => {
            let Ok(req) = dtnext_contract::request::Act9D0ReadNewsRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Act9D0ReadNews {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                activity_id: req.activity_id,
                news_ids: req.news_ids,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Act24sideAlchemy
        | Handler::Act24sideBattleFinish
        | Handler::Act24sideBattleStart
        | Handler::Act24sideEat
        | Handler::Act24sideGetHuntCollectRewards
        | Handler::Act24sideSetTool => {
            activities::act24side::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act13sideClearFlag
        | Handler::Act13sideDailyMissionAccept
        | Handler::Act13sideDailyMissionCancel
        | Handler::Act13sideDailyMissionCommit
        | Handler::Act13sideDailyMissionRandom
        | Handler::Act13sideDailyMissionReplace
        | Handler::Act13sideLongMissionCommit
        | Handler::Act13sideLongMissionCommitBatch => {
            activities::act13side::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::DeepSeaPlace
        | Handler::DeepSeaNode
        | Handler::DeepSeaStory
        | Handler::DeepSeaTreasure
        | Handler::DeepSeaTechTreeUnlock
        | Handler::DeepSeaTechTreeActive
        | Handler::DeepSeaChoice
        | Handler::DeepSeaEvent
        | Handler::DeepSeaBranch => {
            activities::act17side::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act20sideBattleCar
        | Handler::Act20sideExhibitionCar
        | Handler::Act20sideJudge
        | Handler::Act20sidePick
        | Handler::Act20sideClaimPacks
        | Handler::Act20sideRecycle
        | Handler::Act20sideCompetitionStart
        | Handler::Act20sideCompetitionFinish
        | Handler::Act20sideRetroCompetitionStart
        | Handler::Act20sideRetroCompetitionFinish => {
            activities::act20side::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::SiracusaMapAvgItemCardGain
        | Handler::SiracusaMapAvgOptionSelect
        | Handler::SiracusaMapAvgTaskFinish
        | Handler::SiracusaMapCardSelect
        | Handler::SiracusaMapOperaCommentLike
        | Handler::SiracusaMapTaskRingGainReward => {
            activities::act21side::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        activities::side::handlers!() => {
            Ok(activities::side::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await)
        }
        Handler::Act3d0SelectFaction
        | Handler::Act3d0GetGachaInfo
        | Handler::Act3d0GetMilestoneReward
        | Handler::Act3d0Gacha => {
            activities::act3d0::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act5d0GetReward => {
            let Ok(req) = dtnext_contract::request::Act5D0MileStoneRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Act5D0ClaimReward {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                activity_id: req.activity_id,
                reward_id: req.reward_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Act5d1GetInfo
        | Handler::Act5d1GetGoodsList
        | Handler::Act5d1BuyRune
        | Handler::Act5d1BuyGoods => {
            use dtnext_contract::request::{
                Act5D1BuyGoodsRequest, Act5D1BuyRuneRequest, Act5D1GetDetailRequest,
                Act5D1GetGoodsListRequest,
            };

            let action = match handler {
                Handler::Act5d1GetInfo => {
                    let Ok(req) = Act5D1GetDetailRequest::parse(&body) else {
                        return Ok(bad_request());
                    };
                    Act5D1Action::GetInfo {
                        activity_id: req.activity_id,
                        keys: req.keys.unwrap_or_default(),
                    }
                }
                Handler::Act5d1GetGoodsList => {
                    let Ok(req) = Act5D1GetGoodsListRequest::parse(&body) else {
                        return Ok(bad_request());
                    };
                    Act5D1Action::GetGoodsList {
                        activity_id: req.activity_id,
                    }
                }
                Handler::Act5d1BuyRune => {
                    let Ok(req) = Act5D1BuyRuneRequest::parse(&body) else {
                        return Ok(bad_request());
                    };
                    Act5D1Action::BuyRune {
                        activity_id: req.activity_id,
                        stage_id: req.stage_id,
                        rune_id: req.rune_id,
                    }
                }
                Handler::Act5d1BuyGoods => {
                    let Ok(req) = Act5D1BuyGoodsRequest::parse(&body) else {
                        return Ok(bad_request());
                    };
                    Act5D1Action::BuyGoods {
                        activity_id: req.activity_id,
                        good_id: req.good_id,
                        count: req.count,
                    }
                }
                _ => unreachable!("non-act5d1 handler {handler:?}"),
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Act5D1 {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                action,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryCollectionLegacyGetReward
        | Handler::StoryCollectionLegacyUnlockStory
        | Handler::StoryCollectionLegacyFinishStory => {
            activities::story_collection_legacy::dispatch(handler, &state, &uid, &body, clock, endpoint.status)
                .await
        }
        Handler::ArkOdcBattleStart
        | Handler::ArkOdcBattleFinish
        | Handler::ArkOdcSavePosition
        | Handler::ArkOdcTriggerInteraction
        | Handler::ArkOdcRestart => {
            activities::arkodc::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act36sideConfirmDexNavReward => {
            let Ok(req) = dtnext_contract::request::FoodHandbookClaimCollectRewardRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Act36SideClaim {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                activity_id: req.activity_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Act38sideGetInfo
        | Handler::Act38sideCompletePuzzle
        | Handler::Act38sideUseHint
        | Handler::FireworkChangeAnimal
        | Handler::FireworkSavePlateSlots => {
            activities::act38side::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act46sideStartGame
        | Handler::Act46sideMove
        | Handler::Act46sideMining
        | Handler::Act46sideEndRound
        | Handler::Act46sideSettleGame => {
            activities::act46side::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act55sideSettleGame => {
            let Ok(req) = dtnext_contract::request::Act55SideSettleGameRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Act55SideSettleGame {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                activity_id: req.activity_id,
                newspaper_id: req.newspaper_id,
                cards: req.card_list,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UserCheckIn => {
            if dtnext_contract::request::CheckInRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CheckIn {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UserRecvLongTermCheckInReward => {
            let Some(req) =
                dtnext_contract::request::ReceiveLongTermCheckInRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::UserRecvLongTermCheckInReward {
                    uid: uid_for_shard,
                    now,
                    group_id: req.group_id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ActivityGetChainLogInReward => {
            let Some(req) = dtnext_contract::request::GetChainLogInRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::ActivityChainLogInReward {
                    uid: uid_for_shard,
                    now,
                    index: req.index,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ActivityGetChainLogInFinalRewards => {
            let Some(_req) =
                dtnext_contract::request::GetChainLogInFinalRewardsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::ActivityChainLogInFinalRewards {
                    uid: uid_for_shard,
                    now,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BackflowV2GetShowDetail => {
            let Ok(req) = dtnext_contract::request::BackflowV2GetShowDetailRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BackflowV2ShopPreview {
                now: clock.server_time_seconds(),
                shop_ids: req.shop_id_list,
                reply,
            }).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BackflowV2GetDisposableReward
        | Handler::BackflowV2GetSignInReward
        | Handler::BackflowV2GetMissionReward
        | Handler::BackflowV2AutoGetReward
        | Handler::BackflowV2GetPointReward => {
            use dtnext_contract::request as wire;
            use dtnext_rules::backflow::NativeRewardClaim;
            let action = match handler {
                Handler::BackflowV2GetDisposableReward =>
                    wire::BackflowV2GetDisposableRewardRequest::parse(&body).ok()
                        .map(|_| NativeRewardClaim::Welcome),
                Handler::BackflowV2GetSignInReward =>
                    wire::BackflowV2GetSignInRewardRequest::parse(&body).ok()
                        .filter(|req| req.index >= 0)
                        .map(|req| NativeRewardClaim::SignIn(req.index)),
                Handler::BackflowV2GetMissionReward =>
                    wire::BackflowV2GetMissionRewardRequest::parse(&body).ok()
                        .filter(|req| !req.group_id.trim().is_empty())
                        .map(|req| NativeRewardClaim::MissionGroup(req.group_id)),
                Handler::BackflowV2AutoGetReward =>
                    wire::BackflowV2AutoGetRewardRequest::parse(&body).ok()
                        .map(|_| NativeRewardClaim::AllMissions),
                Handler::BackflowV2GetPointReward =>
                    wire::BackflowV2GetPointRewardRequest::parse(&body).ok()
                        .map(|_| NativeRewardClaim::Points),
                _ => unreachable!("already matched a native backflow reward"),
            };
            let Some(action) = action else { return Ok(bad_request()); };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BackflowNativeReward {
                uid: uid_for_shard,
                now,
                action,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BackflowClaim => {
            let Ok(req) = dtnext_contract::request::BackflowClaimRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BackflowClaim {
                uid: uid_for_shard,
                now,
                kind: req.kind.to_owned(),
                id: req.id,
                index: req.index,
                reply,
            }).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ActivityGetOpenServerCheckInReward => {
            let Some(req) =
                dtnext_contract::request::GetOpenServerCheckInRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::ActivityOpenServerCheckInReward {
                    uid: uid_for_shard,
                    now,
                    index: req.index,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ActivityCheckin | Handler::ActivityFloatParadeRaffle => {
            let body = if handler == Handler::ActivityFloatParadeRaffle {
                let Ok(req) = dtnext_contract::request::ActivityFloatParadeRaffleRequest::parse(&body)
                else {
                    return Ok(bad_request());
                };
                serde_json::json!({"activityId": req.activity_id, "strategy": req.strategy})
            } else if path == "/activity/year5General/getInfReward" {
                let Ok(request) = dtnext_contract::request::Act1MainSSGetInfRewardRequest::parse(&body)
                else {
                    return Ok(bad_request());
                };
                serde_json::json!({
                    "activityId": request.activity_id,
                    "rewardCount": request.reward_count,
                })
            } else {
                let Some(body) = dtnext_json::from_slice::<serde_json::Value>(&body)
                    .ok()
                    .filter(serde_json::Value::is_object)
                else {
                    return Ok(bad_request());
                };
                body
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let path_for_shard = path.to_owned();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ActivityCheckin {
                uid: uid_for_shard,
                now,
                path: path_for_shard,
                body,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TemplateTrapSetTrapSquad => {
            let Some(req) = dtnext_contract::request::SetTemplateTrapRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TemplateTrapSetSquad {
                uid: uid_for_shard,
                now,
                trap_domain_id: req.trap_domain_id,
                trap_squad: req.trap_squad,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::PerformanceStoryStartStory => {
            let Some(req) = dtnext_contract::request::PerformanceStoryRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::PerformanceStoryStart {
                uid: uid_for_shard,
                now,
                story_id: req.story_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SurveyStartSurvey => {
            let Some(req) = dtnext_contract::request::StartSurveyRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            if req.survey_id.trim().is_empty() {
                return Ok(bad_request());
            }
            if let Some(url) = state.survey_url(&req.survey_id) {
                let encoded = serde_json::Value::String(url.to_owned()).to_string();
                return Ok(json_ok(dtnext_contract::response::survey_start_survey_body(
                    encoded.as_bytes(),
                )));
            }
            Ok(json_status(
                StatusCode::BAD_REQUEST,
                dtnext_contract::errors::body_with_msg(
                    dtnext_contract::errors::RULE_BAD_REQUEST,
                    "问卷服务暂不可用",
                ),
            ))
        }
        Handler::AprilFoolAct3BattleStart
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
        | Handler::AprilFoolAct4RecvMission => {
            let Some((family, action)) = endpoint
                .path
                .strip_prefix("/aprilFool/")
                .and_then(|path| path.split_once('/'))
            else {
                return Ok(bad_request());
            };
            let Some(args) = april_fool_args(family, action, &body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::AprilFoolCommand {
                uid: uid_for_shard,
                now,
                family: family.to_string(),
                action: action.to_string(),
                args,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ActivityTryGetCharmFirstReward
        | Handler::ActivityRecycleCharms
        | Handler::CharmSetSquad => {
            activities::act12side::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::ActivityArcadeBattleStart
        | Handler::ActivityArcadeBattleFinish
        | Handler::ActivityRewardMilestone
        | Handler::ActivityRewardAllMilestone => {
            activities::arcade::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::ActDpBattleStart | Handler::ActDpBattleFinish => {
            activities::act_dp::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act12d6CreateGame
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
        | Handler::Act12d6BattleEnd => {
            activities::act12d6::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act42d0BattleStart
        | Handler::Act42d0BattleFinish
        | Handler::Act42d0ChallengeStart
        | Handler::Act42d0ChallengeFinish
        | Handler::Act42d0RecvMilestone => {
            activities::act42d0::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::BossRushBattleStart
        | Handler::BossRushBattleFinish
        | Handler::BossRushRelicSelect
        | Handler::BossRushRelicUpgrade => {
            game_modes::boss_rush::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::MainlineBpRewardMilestone
        | Handler::MainlineBpRewardAll
        | Handler::MainlineBpRewardInf => {
            activities::mainline_bp::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::HalfidleBattleStart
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
        | Handler::HalfidleSetAssistChar => {
            activities::halfidle::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        _ => unreachable!("handler dispatched to the wrong domain"),
    }
}

/// 活动动态路由仍使用各自生成的请求契约；嵌套战斗统计交规则层完整校验。
fn april_fool_args(family: &str, action: &str, body: &[u8]) -> Option<serde_json::Value> {
    use dtnext_contract::request;

    macro_rules! battle_start {
        ($request:ty) => {{
            let req = <$request>::parse(body).ok()?;
            Some(serde_json::json!({"stageId": req.stage_id}))
        }};
    }
    macro_rules! battle_finish {
        ($request:ty) => {{
            let req = <$request>::parse(body).ok()?;
            if !req.battle_data.is_object() {
                return None;
            }
            Some(serde_json::json!({"data": req.data, "battleData": req.battle_data}))
        }};
    }

    match (family, action) {
        ("act3fun", "battleStart") => battle_start!(request::Act3FunBattleStartRequst),
        ("act3fun", "battleFinish") => battle_finish!(request::Act3FunBattleFinishRequest),
        ("act4fun", "battleStart") => battle_start!(request::Act4FunBattleStartRequst),
        ("act4fun", "battleFinish") => battle_finish!(request::Act4FunBattleFinishRequest),
        ("act5fun", "battleStart") => battle_start!(request::Act5FunBattleStartRequst),
        ("act5fun", "battleFinish") => battle_finish!(request::Act5FunBattleFinishRequest),
        ("act6fun", "battleStart") => battle_start!(request::Act6FunBattleStartRequest),
        ("act6fun", "battleFinish") => battle_finish!(request::Act6FunBattleFinishRequest),
        ("act7fun", "battleStart") => battle_start!(request::Act7FunBattleStartRequst),
        ("act7fun", "battleFinish") => battle_finish!(request::Act7FunBattleFinishRequest),
        ("act6fun", "recvReward") => {
            let req = request::Act6FunReceiveRewardsRequest::parse(body).ok()?;
            Some(serde_json::json!({"rewardId": req.reward_id}))
        }
        ("act4fun", "liveSettle") => {
            let req = request::Act4FunLiveSettleRequest::parse(body).ok()?;
            if !req.process.is_array() {
                return None;
            }
            Some(serde_json::json!({"liveId": req.live_id, "process": req.process}))
        }
        ("act4fun", "recvMission") => {
            request::Act4FunReceiveMissionRequest::parse(body).ok()?;
            Some(serde_json::json!({}))
        }
        _ => None,
    }
}
