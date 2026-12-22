pub(super) mod act12side {
    use crate::bindings::PlayerResponse;
    use crate::server::PostContext;
    use dtnext_contract::request;
    use dtnext_shard::player_ops::side_story::Act12SideCommand;

    crate::bindings::player_commands! {
        activity_try_get_charm_first_reward(request::GetCharmFirstRewardRequest =>
            Act12SideCommand::FirstReward { activity_id });
        activity_recycle_charms(request::RecycleCharmsRequest => Act12SideCommand::Recycle { activity_id });
        charm_set_squad(request::CharmSetSquadRequest => Act12SideCommand::SetSquad { squad });
    }
}

pub(super) mod act13side {
    use crate::bindings::PlayerResponse;
    use crate::server::{bad_request, PostContext};
    use serde::Deserialize;

    use dtnext_contract::request;
    use dtnext_shard::player_ops::side_story::{Act13Side, Act13SideAction};

    #[derive(Deserialize)]
    struct SearchReward {
        id: Option<String>,
        #[serde(rename = "type")]
        item_type: Option<String>,
    }

    crate::bindings::player_commands! {
        daily_mission_random(req: request::Act13SideDailyMissionSearchRequest) prepare {
            let Ok(reward) = serde_json::from_value::<Option<SearchReward>>(req.reward) else {
                return bad_request();
            };
            let (reward_id, reward_type) =
                reward.map(|reward| (reward.id, reward.item_type)).unwrap_or_default();
        } => Act13Side {
            activity_id: req.activity_id,
            action: Act13SideAction::Search { org_id: req.org_id, reward_id, reward_type },
        };
    }

    crate::bindings::scoped_commands! {
        contract act13side => Act13Side(req) { activity_id: req.activity_id, action } {
            daily_mission_accept =>
                Act13SideAction::Accept { pool_idx: req.pool_idx };
            daily_mission_cancel =>
                Act13SideAction::Cancel { board_idx: req.board_idx };
            daily_mission_commit =>
                Act13SideAction::CommitDaily { board_idx: req.board_idx };
            daily_mission_replace =>
                Act13SideAction::Replace { board_idxs: req.board_idxs, pool_idx: req.pool_idx };
            long_mission_commit =>
                Act13SideAction::CommitLong { mission_id: req.mission_id };
            long_mission_commit_batch =>
                Act13SideAction::CommitGroup { group_id: req.group_id };
            clear_flag => Act13SideAction::ClearFlag { flag: req.flag };
        }
    }
}

pub(super) mod act17side {
    use crate::bindings::PlayerResponse;
    use crate::server::{bad_request, PostContext};
    use dtnext_contract::request;
    use dtnext_shard::player_ops::side_story::{
        Act17Side, Act17SideCommand as Command, Act17SideTechBranch,
    };

    crate::bindings::scoped_commands! {
        contract act17side => Act17Side(req) { group_id: req.group_id, command } {
            deep_sea_place => Command::Discover { place: req.place_id };
            deep_sea_node =>
                Command::Node { place: req.place_id, node: req.node_id };
            deep_sea_story =>
                Command::Story { place: req.place_id, node: req.node_id, story: req.story_key };
            deep_sea_treasure =>
                Command::Treasure { place: req.place_id, node: req.node_id, treasure: req.treasure_id };
            deep_sea_tech_tree_unlock =>
                Command::UnlockTech { place: req.place_id, node: req.node_id, tech: req.tech_tree_id };
            deep_sea_tech_tree_active =>
                Command::ActivateTech { tech: req.tech_tree_id };
            deep_sea_event =>
                Command::Event { place: req.place_id, node: req.node_id, event: req.event_id };
        }
    }

    crate::bindings::player_commands! {
        deep_sea_choice(req: request::DeepSeaSelectChoiceRequest) prepare {
            let Ok(index) = usize::try_from(req.choice_idx) else {
                return bad_request();
            };
        } => Act17Side {
            group_id: req.group_id,
            command: Command::Choice { place: req.place_id, node: req.node_id, index },
        };
        deep_sea_branch(req: request::DeepSeaChangeTechBranchRequest) prepare {
            let Ok(branches) = serde_json::from_value::<Vec<Act17SideTechBranch>>(req.branches) else {
                return bad_request();
            };
        } => Act17Side { group_id: req.group_id, command: Command::Branches { branches } };
    }
}

pub(super) mod act20side {
    use crate::bindings::PlayerResponse;
    use crate::server::assist::select_strangers;
    use crate::server::{send_to_shard, shard_reply, social, PostContext};
    use std::hash::{DefaultHasher, Hash, Hasher};

    use serde_json::{json, Value};

    use dtnext_contract::request;
    use dtnext_shard::player_ops::side_story::{
        Act20SideCommand, Act20SideExhibitionProfile, Act20SideScope,
    };

    use crate::state::{AuthMode, ServerState};

    const REAL_CONTESTANTS: usize = 4;
    const CANDIDATE_PROBES: usize = 12;

    crate::bindings::forward_commands! {
        act20side;
        [Act20SideCommand] {
            battle_car, exhibition_car, claim_packs, recycle,
        }
    }

    pub(crate) async fn judge(
        ctx: PostContext<'_>,
        req: request::CarExhibitionJudgeRequest,
    ) -> PlayerResponse {
        let player = ctx.player();
        let activity_id = req.activity_id;
        let candidates =
            exhibition_candidates(&ctx.state, &ctx.uid, &activity_id, player.now).await;
        player
            .execute(Act20SideCommand::Judge {
                activity_id,
                candidates,
            })
            .await
    }

    pub(crate) async fn pick(
        ctx: PostContext<'_>,
        req: request::CarExhibitionPickRequest,
    ) -> PlayerResponse {
        let now = ctx.clock.server_time_seconds();
        let out = send_to_shard(
            &ctx.state,
            &ctx.uid,
            now,
            Act20SideCommand::Pick {
                activity_id: req.activity_id,
                picked: req.picked,
            },
        )
        .await;
        if out.as_ref().is_some_and(Result::is_ok)
            && social::social_drain(&ctx.state, &ctx.uid, now)
                .await
                .is_err()
        {
            tracing::warn!(uid = %ctx.uid, "exhibition vote delivery deferred");
        }
        shard_reply(out, ctx.endpoint.status)
    }

    crate::bindings::player_commands! {
        competition_start(req: request::CarCompetitionStartRequest) => Act20SideCommand::CompetitionStart {
            scope: Act20SideScope::Activity(req.activity_id),
            stage_id: req.stage_id,
            car: req.car,
        };
        competition_finish(req: request::CarCompetitionFinishRequest) => Act20SideCommand::CompetitionFinish {
            scope: Act20SideScope::Activity(req.activity_id),
            data: req.data,
            battle_data: req.battle_data,
        };
        retro_competition_start(req: request::RetroCarCompetitionStartRequest) =>
            Act20SideCommand::CompetitionStart {
                scope: Act20SideScope::Retro(req.retro_id),
                stage_id: req.stage_id,
                car: req.car,
            };
        retro_competition_finish(req: request::RetroCarCompetitionFinishRequest) =>
            Act20SideCommand::CompetitionFinish {
                scope: Act20SideScope::Retro(req.retro_id),
                data: req.data,
                battle_data: req.battle_data,
            };
    }

    async fn exhibition_candidates(
        state: &ServerState,
        uid: &str,
        id: &str,
        now: i64,
    ) -> Vec<Value> {
        if state.auth_mode == AuthMode::Single || !matches!(id, "act20side" | "act20sre") {
            return Vec::new();
        }
        let mut order = DefaultHasher::new();
        (uid, dtnext_rules::social::daily_start(now)).hash(&mut order);
        let first = order.finish() as usize;
        let (probes, friends) = state.social.read(|social| {
            let friends = social.friends(uid);
            let offset = first % friends.len().max(1);
            let probes = (offset..friends.len())
                .chain(0..offset)
                .filter(|&index| friends[index].uid != uid)
                .take(CANDIDATE_PROBES)
                .map(|index| (index, friends[index].alias.clone()))
                .collect::<Vec<_>>();
            (probes, social.friend_ids(uid))
        });
        let mut candidates = Vec::new();
        for (index, alias) in probes {
            if let Some(mut candidate) = exhibition_profile(state, &friends[index], id, now).await {
                candidate["businessCard"]["aliasName"] = Value::String(alias);
                candidate["businessCard"]["isFriend"] = json!(true);
                candidate["businessCard"]["canRequestFriend"] = json!(false);
                candidates.push(candidate);
                if candidates.len() == REAL_CONTESTANTS {
                    return candidates;
                }
            }
        }
        let Some(registered) = state.router.registered_social_ids() else {
            return candidates;
        };
        let excluded = friends
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(uid));
        for other in select_strangers(&registered, excluded, first, CANDIDATE_PROBES) {
            if let Some(mut candidate) = exhibition_profile(state, other, id, now).await {
                let social_store = &state.social;
                let (is_friend, can_request) = social_store.read(|social| {
                    (
                        social.has_friend(uid, other),
                        social
                            .check_send_request(uid, other, now, social_store.friend_rules())
                            .is_ok(),
                    )
                });
                candidate["businessCard"]["aliasName"] = json!("");
                candidate["businessCard"]["isFriend"] = json!(is_friend);
                candidate["businessCard"]["canRequestFriend"] = json!(can_request);
                candidates.push(candidate);
                if candidates.len() == REAL_CONTESTANTS {
                    break;
                }
            }
        }
        candidates
    }

    async fn exhibition_profile(
        state: &ServerState,
        uid: &str,
        id: &str,
        now: i64,
    ) -> Option<Value> {
        let result = send_to_shard(
            state,
            uid,
            now,
            Act20SideExhibitionProfile {
                activity_id: id.to_owned(),
            },
        )
        .await?
        .ok()?;
        let profile = dtnext_json::from_slice::<Value>(&result.bytes).ok()?;
        profile.is_object().then_some(profile)
    }
}

pub(super) mod act21side {
    use crate::bindings::PlayerResponse;
    use crate::server::PostContext;
    use dtnext_shard::player_ops::side_story::{Act21Side, Act21SideCommand};

    crate::bindings::scoped_commands! {
        contract act21side => Act21Side(req) { group_id: req.group_id, command } {
            siracusa_map_avg_item_card_gain =>
                Act21SideCommand::AvgItemCardGain { task_id: req.task_id, item_card_id: req.item_card_id };
            siracusa_map_avg_option_select =>
                Act21SideCommand::AvgOptionSelect { task_id: req.task_id, option_id: req.option_id };
            siracusa_map_avg_task_finish =>
                Act21SideCommand::AvgTaskFinish { task_id: req.task_id };
            siracusa_map_card_select =>
                Act21SideCommand::CardSelect { card_id: req.card_id.unwrap_or_default() };
            siracusa_map_opera_comment_like =>
                Act21SideCommand::OperaCommentLike { opera_id: req.opera_id, comment_id: req.comment_id };
            siracusa_map_task_ring_gain_reward =>
                Act21SideCommand::TaskRingGainReward { task_ring_id: req.task_ring_id };
        }
    }
}
