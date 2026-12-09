use super::*;

pub(super) async fn dispatch(ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        handler,
        clock,
        state,
        uid,
        body,
        endpoint,
        content_type,
        origin,
        host,
        pixel_reviewer,
        ..
    } = ctx;
    match handler {
        Handler::EnemyDuelSingleBattleStart
        | Handler::EnemyDuelSingleBattleFinish
        | Handler::EnemyDuelStartMatch
        | Handler::EnemyDuelQueryMatch
        | Handler::EnemyDuelCreateTeam
        | Handler::EnemyDuelJoinTeam
        | Handler::EnemyDuelMultiBattleStart
        | Handler::EnemyDuelMultiBattleFinish => {
            multiplayer::enemy_duel::dispatch(handler, &state, &uid, &body, clock, host).await
        }
        Handler::MultiplayCopySquad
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
        | Handler::MultiplayUploadClientLog => {
            multiplayer::multiplay::dispatch(handler, &state, &uid, &body, clock, host).await
        }
        Handler::MultiplayVerify2GetInfo
        | Handler::MultiplayVerify2SetSquads
        | Handler::MultiplayVerify2CreateTeam
        | Handler::MultiplayVerify2JoinTeam
        | Handler::MultiplayVerify2StartMatch
        | Handler::MultiplayVerify2QueryMatch
        | Handler::MultiplayVerify2BattleStart
        | Handler::MultiplayVerify2BattleFinish
        | Handler::MultiplayVerify2GuideBattleStart
        | Handler::MultiplayVerify2GuideBattleFinish
        | Handler::MultiplayVerify2Report => {
            multiplayer::multiplay_verify2::dispatch(handler, &state, &uid, &body, clock, host).await
        }
        Handler::MultiplayV3GetInfo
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
        | Handler::MultiplayV3SettleLike => {
            multiplayer::multiplay_v3::dispatch(handler, &state, &uid, &body, clock, host).await
        }
        Handler::AutoChessSyncInfo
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
        | Handler::AutoChessChooseSkinVoice => {
            let legacy_season = endpoint.path.starts_with("/activity/autochessSeason/");
            multiplayer::autochess::dispatch(handler, &state, &uid, &body, clock, host, legacy_season)
                .await
        }
        Handler::AutoChessVerify1BattleStart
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
        | Handler::AutoChessVerify1RoundBattleFinish => {
            multiplayer::autochess_verify1::dispatch(handler, &state, &uid, &body, clock).await
        }
        Handler::ArkhubEnterHall
        | Handler::ArkhubSyncInfo
        | Handler::ArkhubGetFriendUidList
        | Handler::ArkhubSetSecretary
        | Handler::ArkhubSetSquad
        | Handler::ArkhubSavePixelArt
        | Handler::ArkhubGetPixelArt
        | Handler::ArkhubReport
        | Handler::ArkhubReviewPixelArt => Ok(crate::arkhub::http_dispatch(handler, crate::arkhub::HttpRequest {
            state: &state, uid: &uid, body: &body, content_type: &content_type, origin: &origin, host, clock,
            pixel_reviewer,
        }).await),
        Handler::TeamQuestRefreshInfo
        | Handler::TeamQuestConfirmMissionList
        | Handler::TeamQuestJoinTeam
        | Handler::TeamQuestLeaveTeam => {
            multiplayer::team_quest::dispatch(
                handler,
                &state,
                &uid,
                &body,
                clock.server_time_seconds(),
                endpoint.status,
            )
            .await
        }
        Handler::InviteRefreshList => Ok(multiplayer::invite::refresh(&state, &uid, &body, clock, endpoint.status).await),
        Handler::InviteSend => Ok(multiplayer::invite::send(&state, &uid, &body, clock, endpoint.status).await),
        Handler::InviteProcess => Ok(multiplayer::invite::process(&state, &uid, &body, clock, endpoint.status).await),
        Handler::InviteSwitchAccept => Ok(multiplayer::invite::switch_accept(&state, &uid, &body, clock, endpoint.status).await),
        Handler::InterlockMilestone
        | Handler::InterlockMilestoneBatch
        | Handler::InterlockRefreshSquad
        | Handler::InterlockSetSquad
        | Handler::InterlockSetDefend
        | Handler::InterlockBattleStart
        | Handler::InterlockBattleFinish
        | Handler::InterlockFinalBattleStart
        | Handler::InterlockFinalBattleFinish => {
            multiplayer::interlock::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::ActivityFootballBattleStart | Handler::ActivityFootballBattleFinish => {
            multiplayer::football::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        _ => unreachable!("handler dispatched to the wrong domain"),
    }
}
