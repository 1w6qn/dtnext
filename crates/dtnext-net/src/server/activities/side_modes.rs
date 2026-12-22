pub(super) mod act24side {
    use crate::bindings::PlayerResponse;
    use crate::server::{bad_request, PostContext};
    use dtnext_contract::request;
    use dtnext_shard::player_ops::side_story::{Act24Side, Act24SideCommand};

    crate::bindings::scoped_commands! {
        Act24Side(req) { activity_id: req.activity_id, command } {
            eat: Act24SideEatRequest => Act24SideCommand::Eat { meal: req.meal };
            set_tool: Act24SideSetToolRequest => Act24SideCommand::SetTool { tools: req.tools };
            get_hunt_collect_rewards: Act24sideGetHuntWikiRewardRequest =>
                Act24SideCommand::GetHuntCollectRewards;
        }
    }

    crate::bindings::player_commands! {
        alchemy(req: request::Act24SideAlchemyRequest) prepare {
            let Ok(items) = serde_json::from_value(req.items) else {
                return bad_request();
            };
        } => Act24Side {
            activity_id: req.activity_id,
            command: Act24SideCommand::Alchemy { gacha_box: req.gacha_box, items },
        };
        battle_start(req: request::Act24sideBattleStartRequest, start_battle_with_assist(assist)) => Act24Side {
            activity_id: req.activity_id,
            command: Act24SideCommand::BattleStart {
                stage_id: req.stage_id,
                use_practice_ticket: req.use_practice_ticket.unwrap_or(false),
                squad: req.squad,
                assist_friend: assist.assist_friend,
                provider_uid: assist.provider_uid,
                provider_is_friend: assist.provider_is_friend,
                is_replay: req.is_replay.unwrap_or(false),
            },
        };
        battle_finish(req: request::Act24sideBattleFinishRequest, finish_battle("act24side")) => Act24Side {
            activity_id: req.activity_id,
            command: Act24SideCommand::BattleFinish {
                data: req.data,
                battle_data: (!req.battle_data.is_null()).then_some(req.battle_data),
            },
        };
    }
}

pub(super) mod act46side {
    use crate::bindings::PlayerResponse;
    use crate::server::{bad_request, PostContext};
    use dtnext_contract::request;
    use dtnext_shard::player_ops::side_story::Act46SideCommand;

    crate::bindings::player_commands! {
        start_game(request::MonopolyStartGameRequest => Act46SideCommand::StartGame { activity_id, stage_id });
        move_to(req: request::MonopolyMoveRequest) prepare {
            let Ok(index) = i32::try_from(req.index) else {
                return bad_request();
            };
        } => Act46SideCommand::Move { activity_id: req.activity_id, index };
        mining(req: request::MonopolyMiningRequest) prepare {
            let Ok(index) = i32::try_from(req.index) else {
                return bad_request();
            };
        } => Act46SideCommand::Mining { activity_id: req.activity_id, index };
        end_round(request::MonopolyEndRoundRequest => Act46SideCommand::EndRound { activity_id });
        settle_game(request::MonopolySettleGameRequest => Act46SideCommand::SettleGame { activity_id });
    }
}

pub(super) mod arcade {
    use crate::bindings::PlayerResponse;
    use crate::server::{bad_request, start_battle_assist, PostContext};
    use dtnext_contract::request;
    use dtnext_shard::player_ops::arcade::ArcadeCommand;
    use dtnext_shard::player_ops::side_story::Act12SideCommand;

    crate::bindings::player_commands! {
        activity_arcade_battle_start(req: request::ArcadeStartBattleRequest) prepare {
            let assist_friend = start_battle_assist(&req.assist_friend);
            if !req.assist_friend.is_null() && assist_friend.is_none() {
                return bad_request();
            }
        } => ArcadeCommand::Start {
            activity_id: req.activity_id,
            stage_id: req.stage_id,
            squad: req.squad,
            assist_friend,
        };
        activity_arcade_battle_finish(request::ArcadeFinishBattleRequest =>
            ArcadeCommand::Finish { activity_id, data, battle_data });
    }

    pub(crate) async fn activity_reward_milestone(
        ctx: PostContext<'_>,
        req: request::ActivityRewardMilestoneRequest,
    ) -> PlayerResponse {
        claim(ctx, req.activity_id, Some(req.milestone_id)).await
    }

    pub(crate) async fn activity_reward_all_milestone(
        ctx: PostContext<'_>,
        req: request::ActivityRewardAllMilestoneRequest,
    ) -> PlayerResponse {
        claim(ctx, req.activity_id, None).await
    }

    async fn claim(
        ctx: PostContext<'_>,
        activity_id: String,
        milestone_id: Option<String>,
    ) -> PlayerResponse {
        if matches!(activity_id.as_str(), "act12side" | "act12sre") {
            return ctx
                .player()
                .execute(Act12SideCommand::ClaimMilestone {
                    activity_id,
                    milestone_id,
                })
                .await;
        }
        ctx.player()
            .execute(ArcadeCommand::Claim {
                activity_id,
                milestone_id,
            })
            .await
    }
}

pub(super) mod halfidle {
    use crate::bindings::PlayerResponse;
    use crate::server::{bad_request, PostContext};
    use dtnext_contract::request;
    use dtnext_rules::halfidle::{Action, Upgrade};
    use dtnext_shard::player_ops::halfidle::Halfidle;
    use serde_json::json;

    crate::bindings::scoped_commands! {
        Halfidle(r) { activity_id: r.activity_id, command } {
            battle_start: Act1VHalfIdleBattleStartRequest =>
                Action::Start { stage: r.stage_id, slots: r.slots, traps: r.traps };
            battle_finish: Act1VHalfIdleBattleFinishRequest =>
                Action::Finish { data: r.data, stats: r.battle_data, settlement: r.halfidle_data };
            refresh_product: Act1VHalfIdleRefreshRequest => Action::RefreshProduct;
            harvest: Act1VHalfIdleHarvestRequest => Action::Harvest;
            unlock_tech: Act1VHalfIdleUnlockTechRequest => Action::UnlockTech(r.tech_id);
            recruit_normal: Act1VHalfIdleRecruitNormalRequest =>
                Action::RecruitNormal { pool: r.pool_id, count: r.count };
            recruit_direct: Act1VHalfIdleRecruitDirectRequest =>
                Action::RecruitDirect { pool: r.pool_id, character: r.char_id };
            upgrade_char: Act1VHalfIdleCharUpgradeLevelRequest =>
                Action::Upgrade { character: r.char_id, target: r.dest_lvl, kind: Upgrade::Level };
            upgrade_skill: Act1VHalfIdleCharUpgradeSkillRequest =>
                Action::Upgrade { character: r.char_id, target: r.dest_lvl, kind: Upgrade::Skill };
            evolve_char: Act1VHalfIdleCharUpgradeEliteRequest =>
                Action::Upgrade { character: r.char_id, target: r.dest_evolve_phase, kind: Upgrade::Evolve };
        }
    }

    crate::bindings::player_commands! {
        replace_rate(r: request::Act1VHalfIdleReplaceIncomeRequest) prepare {
            if !matches!(r.replace, 0 | 1) {
                return bad_request();
            }
        } => Halfidle {
            activity_id: r.activity_id,
            command: Action::ReplaceRate { stage: r.stage_id, replace: r.replace == 1 },
        };
        set_assist_char(r: request::Act1VHalfIdleSetAssistRequest, execute_with_assist(snapshot)) => {
            let friend = if snapshot.is_null() { snapshot } else { json!({"assistChar": snapshot}) };
            Halfidle {
                activity_id: r.activity_id,
                command: Action::SetAssist { index: r.index, friend },
            }
        };
    }
}
