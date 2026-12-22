pub(super) mod act3d0 {
    use crate::bindings::PlayerResponse;
    use crate::server::PostContext;
    use dtnext_contract::request;
    use dtnext_shard::player_ops::activity::{Act3D0, Act3D0Command, Act3D0GachaInfo};

    crate::bindings::scoped_commands! {
        Act3D0(req) { activity_id: req.activity_id, command } {
            select_faction: Act3D0SelectFactionRequest =>
                Act3D0Command::SelectFaction { faction: req.faction };
            get_milestone_reward: Act3D0MileStoneRequest =>
                Act3D0Command::ClaimMilestone { reward_id: req.reward_id };
            gacha: Act3D0GachaRequest => Act3D0Command::Draw { pool_id: req.pool_id, count: req.count };
        }
    }

    crate::bindings::player_commands! {
        get_gacha_info(request::Act3D0GachaInfoRequest => Act3D0GachaInfo { activity_id });
    }
}

pub(super) mod act12d6 {
    use crate::bindings::PlayerResponse;
    use crate::server::{bad_request, PostContext};
    use dtnext_contract::request;
    use dtnext_shard::player_ops::activity::{Act12D6, Act12D6Command};
    use serde_json::Value;

    crate::bindings::scoped_commands! {
        Act12D6(req) { activity_id: req.activity_id, command } {
            create_game: Act12D6CreateGameRequest => Act12D6Command::Create { mode: req.mode };
            give_up_game: Act12D6GiveUpGameRequest => Act12D6Command::GiveUp;
            finish_game: Act12D6FinishGameRequest => Act12D6Command::Finish;
            upgrade_out_buff: Act12D6UpgradeOutBuffRequest =>
                Act12D6Command::Upgrade { buff_id: req.buff_id };
            milestone_reward: Act12D6MileStoneRewardRequest =>
                Act12D6Command::Claim { milestone_id: req.mid };
            milestone_reward_try_best: Act12D6MileStoneRewardTryBestRequest => Act12D6Command::ClaimAll;
        }
    }

    crate::bindings::scoped_commands! {
        Act12D6(req) { activity_id: "act12d6".to_owned(), command } {
            choose_initial_relic: RoguelikeSelectInitialRelicRequest =>
                Act12D6Command::ChooseInitialRelic { select: req.select };
            choose_initial_scene: RoguelikeSelectInitialChoiceRequest =>
                Act12D6Command::ChooseInitialScene { choice_id: req.choice_id };
            choose_initial_recruit: RoguelikeSelectInitialRecruitRequest =>
                Act12D6Command::ChooseInitialRecruit { select: req.select };
            buy_goods: RoguelikeBuyGoodsRequest => Act12D6Command::BuyGoods { select: req.select };
            select_reward: RoguelikeSelectRewardRequest =>
                Act12D6Command::SelectReward { select: req.select };
            select_choice: RoguelikeSelectChoiceRequest =>
                Act12D6Command::SelectChoice { choice: req.choice };
            activate_ticket: RoguelikeActivateTicketRequest =>
                Act12D6Command::ActivateTicket { ticket_index: req.ticket_index };
            recruit_char: RoguelikeRecruitCharRequest =>
                Act12D6Command::RecruitChar { ticket_index: req.ticket_index, inst_id: req.inst_id };
            upgrade_char: RoguelikeUpgradeCharRequest =>
                Act12D6Command::UpgradeChar { ticket_index: req.ticket_index, inst_id: req.inst_id };
            battle_end: RoguelikeFinishBattleRequest => Act12D6Command::BattleEnd {
                data: req.data,
                battle_data: req.battle_data,
                battle_log: req.battle_log,
            };
        }
    }

    crate::bindings::player_commands! {
        move_to(req: request::RoguelikeMoveToRequest) prepare {
            let Some((x, y)) = node_position(&req.to) else {
                return bad_request();
            };
        } => Act12D6 { activity_id: "act12d6".to_owned(), command: Act12D6Command::MoveTo { x, y } };
        finish_node(_: request::RoguelikeFinishNodeRequest) =>
            Act12D6 { activity_id: "act12d6".to_owned(), command: Act12D6Command::FinishNode };
        battle_start(req: request::RoguelikeStartBattleRequest) prepare {
            let (Some((x, y)), Some(stage_id)) = (node_position(&req.to), req.stage_id) else {
                return bad_request();
            };
        } => Act12D6 {
            activity_id: "act12d6".to_owned(),
            command: Act12D6Command::BattleStart { x, y, stage_id, squad: req.squad },
        };
    }

    fn node_position(to: &Value) -> Option<(i64, i64)> {
        let x = to.get("x")?.as_i64()?;
        let y = to.get("y")?.as_i64()?;
        Some((x, y))
    }
}

pub(super) mod act42d0 {
    use crate::bindings::PlayerResponse;
    use crate::server::{bad_request, PostContext};
    use dtnext_contract::request;
    use dtnext_shard::player_ops::activity::{Act42D0, Act42D0Command};

    crate::bindings::player_commands! {
        battle_start(req: request::Act42D0NormalBattleStartRequest, execute_with_assist(assist_friend)) => Act42D0 {
            activity_id: req.act_id,
            command: Act42D0Command::Start {
                stage_id: req.stage_id,
                challenge: false,
                buffs: req.buffs.unwrap_or_default(),
                squad: req.squad,
                assist_friend,
            },
        };
        challenge_start(req: request::Act42D0ChallengeBattleStartRequest, execute_with_assist(assist_friend)) =>
            Act42D0 {
                activity_id: req.act_id,
                command: Act42D0Command::Start {
                    stage_id: req.stage_id,
                    challenge: true,
                    buffs: Vec::new(),
                    squad: req.squad,
                    assist_friend,
                },
            };
        battle_finish(req: request::Act42D0NormalBattleFinishRequest) prepare {
            if !req.battle_data.is_object() {
                return bad_request();
            }
        } => Act42D0 {
            activity_id: req.act_id,
            command: Act42D0Command::Finish {
                challenge: false,
                data: req.data,
                battle_data: req.battle_data,
            },
        };
        challenge_finish(req: request::Act42D0ChallengeBattleFinishRequest) prepare {
            if !req.battle_data.is_object() {
                return bad_request();
            }
        } => Act42D0 {
            activity_id: req.act_id,
            command: Act42D0Command::Finish {
                challenge: true,
                data: req.data,
                battle_data: req.battle_data,
            },
        };
        recv_milestone(req: request::Act42D0RecvMilestoneRequest) => Act42D0 {
            activity_id: req.act_id,
            command: Act42D0Command::Claim { milestones: req.milestones },
        };
    }
}

pub(super) mod mainline_bp {
    use crate::bindings::PlayerResponse;
    use crate::server::PostContext;
    use dtnext_contract::request;
    use dtnext_shard::player_ops::activity::{MainlineBp, MainlineBpClaim};

    crate::bindings::player_commands! {
        reward_milestone(req: request::MainlineBpRewardMilestoneRequest) => MainlineBp {
            activity_id: req.activity_id,
            claim: MainlineBpClaim::Milestone(req.milestone_id),
        };
        reward_all(req: request::MainlineBpRewardAllRequest) => MainlineBp {
            activity_id: req.activity_id,
            claim: MainlineBpClaim::All(req.inf_milestone_cnt),
        };
        reward_inf(req: request::MainlineBpRewardInfRequest) => MainlineBp {
            activity_id: req.activity_id,
            claim: MainlineBpClaim::Infinite(req.inf_milestone_cnt),
        };
    }
}

pub(super) mod missions {
    use crate::bindings::PlayerResponse;
    use crate::server::PostContext;
    use dtnext_contract::request;
    use dtnext_shard::player_ops::activity::{
        ActivityMissionClaim, ClaimCollectionRewards, ConfirmActivityMission,
    };

    crate::bindings::player_commands! {
        confirm_mission(req: request::ActivityConfirmMissionRequest) => ConfirmActivityMission {
            activity_id: req.activity_id,
            claim: ActivityMissionClaim::Single(req.mission_id),
        };
        confirm_mission_group(req: request::ActivityConfirmMissionGroupRequest) => ConfirmActivityMission {
            activity_id: req.activity_id,
            claim: ActivityMissionClaim::Group(req.group_id),
        };
        confirm_mission_list(req: request::ActivityMissionCheckRequest) => ConfirmActivityMission {
            activity_id: req.activity_id,
            claim: ActivityMissionClaim::List(req.mission_ids),
        };
        get_collection_reward(request::ActivityGetCollectionRewardRequest =>
            ClaimCollectionRewards { activity_id, index });
    }
}
