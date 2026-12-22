mod challenge_modes {
    use super::*;
    use crate::bindings::PlayerResponse;
    use dtnext_contract::request;
    use dtnext_rules::vec_break::Version as VecBreakVersion;
    use dtnext_shard::player_ops;

    crate::bindings::forward_commands! {
        challenge_modes;
        [player_ops::vec_break] {
            vec_break_original_battle_finish as VecBreakOriginalFinish,
            vec_break_v2_change_buff_list as VecBreakChangeBuff,
            vec_break_v2_defend_start as VecBreakDefendStart,
            vec_break_v2_defend_finish as VecBreakDefendFinish,
            vec_break_v2_battle_finish as VecBreakOffenseFinish,
        }
        [player_ops::rune] {
            recal_rune_battle_start, recal_rune_battle_finish,
            recal_rune_gain_season_reward as RecalRuneSeasonReward,
        }
    }

    crate::bindings::player_commands! {
        vec_break_v2_get_season_record(_: request::VecBreakV2SeasonRecordRequest) =>
            player_ops::vec_break::VecBreakSeasonRecord {};
        rune_battle_start(request: request::RuneStartBattleRequest) =>
            player_ops::rune::RuneArchiveBattleStart { request };
        rune_battle_finish(request::RuneFinishBattleRequest => player_ops::rune::RuneArchiveBattleFinish { data });
        vec_break_original_set_defend(req: request::VecBreakSetDefendRequest) =>
            player_ops::vec_break::VecBreakSetDefend {
                version: VecBreakVersion::Original,
                activity_id: req.activity_id,
                stage_id: req.stage_id,
                squad_slots: req.squad_slots,
            };
        vec_break_original_battle_start(req: request::VecBreakStartBattleRequest, execute_with_assist(assist_char)) =>
            player_ops::vec_break::VecBreakOriginalStart {
                stage_id: req.stage_id,
                squad: req.squad,
                assist_char,
            };
        vec_break_v2_set_defend(req: request::VecBreakV2SetDefendRequest) =>
            player_ops::vec_break::VecBreakSetDefend {
                version: VecBreakVersion::V2,
                activity_id: req.activity_id,
                stage_id: req.stage_id,
                squad_slots: req.squad_slots,
            };
        vec_break_v2_battle_start(req: request::VecBreakV2OffenseStartBattleRequest, execute_with_assist(assist_char)) =>
            player_ops::vec_break::VecBreakOffenseStart {
                activity_id: req.activity_id,
                stage_id: req.stage_id,
                squad: req.squad,
                assist_char,
            };
    }
}

mod crisis {
    use super::*;
    use crate::bindings::PlayerResponse;
    use dtnext_contract::request;
    use dtnext_shard::player_ops;

    crate::bindings::forward_commands! {
        crisis;
        [player_ops::crisis] {
            buy_goods as CrisisBuyGoods, unlock_map_rank as CrisisUnlockMapRank,
            v2_confirm_missions as CrisisV2ConfirmMissions, v2_buy_good as CrisisV2BuyGood,
        }
    }

    crate::bindings::player_commands! {
        get_info(_: request::CrisisV1GetInfoRequest) => player_ops::crisis::CrisisGetInfo {};
        battle_start(req: request::CrisisV1BattleStartRequest) prepare {
            let Ok(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
                return bad_request();
            };
            // 带 seed 的原生开战先在客户端验签。没有签名服务时不可创建无法结算的凭证。
            if req.seed.is_some() {
                return service_unavailable();
            }

            let used_assist = match &req.assist_friend {
                serde_json::Value::Null => false,
                serde_json::Value::String(id) => !id.is_empty(),
                _ => true,
            };
        } => player_ops::crisis::CrisisBattleStart {
            stage_id: req.stage_id,
            rune: req.rune,
            used_assist,
            stage_type,
            start_ts: req.start_ts,
        };
        battle_finish(req: request::CrisisV1BattleFinishRequest) =>
            player_ops::crisis::CrisisBattleFinish { data: req.data.unwrap_or_default() };
        challenge_reward_task(req: request::CrisisV1ChallengeRewardTaskRequest) prepare {
            let Ok(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
                return bad_request();
            };
        } => player_ops::crisis::CrisisChallengeReward {
            season_id: req.season_id.unwrap_or_default(),
            task_id: Some(req.task_id),
            point_id: None,
            claim_all: false,
            stage_type: stage_type.unwrap_or(CRISIS_V1_PERMANENT_STAGE_TYPE),
        };
        challenge_reward_point(req: request::CrisisV1ChallengeRewardPointRequest) prepare {
            let Ok(legacy_point) = req.point_id.as_deref().map(str::parse::<i64>).transpose() else {
                return bad_request();
            };
            let point = match (req.point, legacy_point) {
                (Some(point), Some(legacy)) if point != legacy => return bad_request(),
                (Some(point), _) | (None, Some(point)) => point,
                (None, None) => return bad_request(),
            };
            let Ok(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
                return bad_request();
            };
        } => player_ops::crisis::CrisisChallengeReward {
            season_id: req.season_id.unwrap_or_default(),
            task_id: None,
            point_id: Some(point),
            claim_all: false,
            stage_type: stage_type.unwrap_or(CRISIS_V1_PERMANENT_STAGE_TYPE),
        };
        challenge_reward_all(req: request::CrisisV1ChallengeRewardAllRequest) prepare {
            let Ok(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
                return bad_request();
            };
        } => player_ops::crisis::CrisisChallengeReward {
            season_id: req.season_id.unwrap_or_default(),
            task_id: None,
            point_id: None,
            claim_all: true,
            stage_type: stage_type.unwrap_or(CRISIS_V1_PERMANENT_STAGE_TYPE),
        };
        get_good_list(_: request::CrisisV1GetGoodListRequest) =>
            player_ops::crisis::CrisisGetGoodList {};
        get_all_items(_: request::CrisisV1GetAllItemsRequest) =>
            player_ops::crisis::CrisisGetAllItems {};
        unlock_rune(req: request::CrisisV1UnlockRuneRequest) prepare {
            let rune_ids = match req.rune_id {
                serde_json::Value::String(id) => vec![id],
                value => {
                    let Ok(ids) = serde_json::from_value::<Vec<String>>(value) else {
                        return bad_request();
                    };
                    ids
                }
            };
        } => player_ops::crisis::CrisisUnlockRune {
            season_id: req.season_id,
            stage_id: req.stage_id,
            rune_ids,
        };
        v2_get_info(_: request::CrisisV2GetInfoRequest) => player_ops::crisis::CrisisV2GetInfo {};
        v2_battle_start(req: request::CrisisV2BattleStartRequest, execute_with_assist(assist)) =>
            player_ops::crisis::CrisisV2BattleStart {
                map_id: req.map_id,
                rune_slots: req.rune_slots,
                squad: req.squad,
                assist,
            };
        v2_battle_finish(req: request::CrisisV2BattleFinishRequest) =>
            player_ops::crisis::CrisisV2BattleFinish {
                encrypted: req.data.unwrap_or_default(),
                battle_data: req.battle_data,
            };
        v2_get_snapshot(_: request::CrisisV2GetSnapshotRequest) =>
            player_ops::crisis::CrisisV2GetSnapshot {};
        v2_get_good_list(_: request::CrisisV2GetGoodListRequest) =>
            player_ops::crisis::CrisisV2GetGoodList {};
    }

    const CRISIS_V1_PERMANENT_STAGE_TYPE: i64 = 1;

    fn crisis_v1_stage_type(value: &serde_json::Value) -> Result<Option<i64>, ()> {
        let kind = match value.as_str() {
            Some("TEMPORARY" | "0") => Some(0),
            Some("PERMANENT" | "1") => Some(1),
            Some("TRAINING" | "2") => Some(2),
            _ if value.is_null() => return Ok(None),
            _ => value.as_i64().filter(|kind| (0..=2).contains(kind)),
        };
        kind.map(Some).ok_or(())
    }
}

mod tower {
    use super::battle_support::resolve_tower_assists;
    use super::*;
    use crate::bindings::PlayerResponse;
    use dtnext_contract::request;
    use dtnext_shard::player_ops;

    crate::bindings::forward_commands! {
        tower;
        [player_ops::tower] {
            init_god_card as TowerInitGodCard, init_game as TowerInitGame,
            battle_start as TowerBattleStart, battle_finish as TowerBattleFinish,
            recrute_sub_god_card as TowerChooseSubGodCard, layer_reward as TowerLayerReward,
        }
    }

    crate::bindings::player_commands! {
        create_game(req: request::ClimbTowerCreateGameRequest) => player_ops::tower::TowerCreateGame {
            tower: req.tower,
            is_hard: req.is_hard.unwrap_or(false),
        };
    }

    pub(crate) async fn init_card(
        ctx: PostContext<'_>,
        req: request::ClimbTowerInitSquadRequest,
    ) -> PlayerResponse {
        let resolved_assists = match resolve_tower_assists(
            &ctx.state,
            &ctx.uid,
            ctx.clock.server_time_seconds(),
            &req.assist,
        )
        .await
        {
            Ok(assists) => assists,
            Err(response) => return response,
        };
        ctx.player()
            .execute(player_ops::tower::TowerInitCard {
                slots: req.slots,
                assist: req.assist,
                resolved_assists,
            })
            .await
    }

    crate::bindings::player_commands! {
        halftime_recruit(req: request::ClimbTowerHalftimeRecruitRequest) =>
            player_ops::tower::TowerRecruit {
                group_id: req.group_id.unwrap_or_default(),
                char_id: req.char_id.unwrap_or_default(),
                give_up: req.give_up.unwrap_or(false),
            };
        settle_game(_: ()) => player_ops::tower::TowerSettleGame {};
        season_missons_award(req: request::ClimbTowerSeasonMissionAwardRequest) prepare {
            let Ok(mission_ids) = serde_json::from_value::<Option<Vec<String>>>(req.mission_ids) else {
                return bad_request();
            };
        } => player_ops::tower::TowerSeasonMissionAward {
            mission_ids: mission_ids.unwrap_or_default(),
        };
        sweep_game(req: request::ClimbTowerSweepRequest) prepare {
            let Ok(inst_ids) = serde_json::from_value::<Option<Vec<i64>>>(req.inst_ids) else {
                return bad_request();
            };
        } => player_ops::tower::TowerSweepGame {
            tower: req.tower,
            is_hard: req.is_hard,
            item_id: req.item_id,
            inst_ids: inst_ids.unwrap_or_default(),
        };
    }
}
