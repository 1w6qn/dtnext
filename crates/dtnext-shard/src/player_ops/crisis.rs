use crate::*;

player_operation! { |worker, uid, now|
    CrisisGetInfo {} [Skip] => {
        let tables = worker.crisis_tables();
        worker.commit_user_request_checked(uid, now, OP_CRISIS_GET_INFO, |player, package| {
            let out = dtnext_rules::crisis::v1_get_info(&mut player.player, package, &tables, now)?;
            let data = serde_json::to_vec(&out.data)?;
            Ok(ShardReply::plain(response::crisis_get_info_body(
                out.ts, &data, player.take_delta_part().as_bytes(),
            )))
        })
    }
    CrisisBattleStart {
        stage_id: String,
        rune: Vec<String>,
        used_assist: bool,
        stage_type: Option<i64>,
        start_ts: Option<i64>,
    } [Ordinary] => {
        let tables = worker.crisis_tables();
        let battle_id = random_battle_id();
        worker.commit_user_request_checked(uid, now, OP_CRISIS_BATTLE_START, |player, _| {
            dtnext_rules::crisis::v1_battle_start_live(
                &mut player.player,
                &tables,
                now,
                &stage_id,
                &rune,
                used_assist,
                &battle_id,
                stage_type,
                start_ts,
            )?;
            let id = serde_json::to_vec(&battle_id)?;
            Ok(ShardReply::plain(response::crisis_battle_start_body(
                0,
                &id,
                br#""""#,
                player.take_delta_part().as_bytes(),
            )))
        })
    }
    CrisisBattleFinish { data: String } [Skip] => {
        let tables = worker.crisis_tables();
        let season_id = tables.v1_season_id();
        worker.commit_user_request_checked(uid, now, OP_CRISIS_BATTLE_FINISH, |player, package| {
            let out = dtnext_rules::crisis::v1_battle_finish_live(
                &mut player.player, &tables, now, &data,
            )?;
            if let Some(package) = package.filter(|_| out.cleared) {
                dtnext_rules::medal_progress::settle_crisis_v1_medals(&mut player.player, package, now, &season_id)?;
            }
            let update = serde_json::to_vec(
                &serde_json::json!({
                    "point": {"before": out.before, "after": out.after},
                    "completeness": {"before": out.completeness_before, "after": out.completeness_after},
                    "unlocked": out.unlocked,
                }),
            )?;
            Ok(ShardReply::plain(response::crisis_battle_finish_body(
                0, out.score, &update, out.ts, player.take_delta_part().as_bytes(),
            )))
        })
    }
    CrisisChallengeReward {
        season_id: String,
        task_id: Option<String>,
        point_id: Option<i64>,
        claim_all: bool,
        stage_type: i64,
    } [Ordinary] => {
        use dtnext_rules::crisis::{StageKind, V1Claim};

        let tables = worker.crisis_tables();
        let kind = StageKind::try_from(stage_type)?;
        let (op, claim) = match (claim_all, point_id, task_id.as_deref()) {
            (true, _, _) => (OP_CRISIS_CHALLENGE_REWARD_ALL, V1Claim::All),
            (_, Some(point), _) => (OP_CRISIS_CHALLENGE_REWARD_POINT, V1Claim::Point(point)),
            (_, _, Some(task)) => (OP_CRISIS_CHALLENGE_REWARD_TASK, V1Claim::Task(task)),
            _ => return Err(ShardError::from(dtnext_rules::RuleError::bad_request("缺少危机合约 V1 挑战标识"))),
        };
        worker.commit_event_request(uid, now, op, |player, package| {
            let out = dtnext_rules::crisis::v1_claim_live(
                &mut player.player, package, &tables, now, &season_id, kind, claim,
            )?;
            if let Some(package) = package.filter(|_| !out.is_empty()) {
                dtnext_rules::medal_progress::settle_crisis_v1_medals(
                    &mut player.player, package, now, &tables.v1_season_id(),
                )?;
            }
            let items = serde_json::to_vec(&out)?;
            let part = player.take_delta_part();
            Ok(ShardReply::plain(match claim {
                V1Claim::All => response::crisis_challenge_reward_all_body(&items, part.as_bytes()),
                V1Claim::Point(point) => response::crisis_challenge_reward_point_body(
                    point, &items, part.as_bytes(),
                ),
                V1Claim::Task(task) => response::crisis_challenge_reward_task_body(
                    &serde_json::to_vec(task)?, &items, part.as_bytes(),
                ),
            }))
        })
    }
    CrisisGetGoodList {} [Ordinary] => {
        let tables=worker.crisis_tables();
        worker.commit_user_request_checked(uid,now,crate::persist::OP_CRISIS_GET_GOOD_LIST,|player,package|{
            dtnext_rules::crisis::shop::refresh(&mut player.player,package,now,false)?;
            let body=dtnext_rules::crisis::shop::list(&mut player.player,package,&tables,now,false)?;
            ShardWorker::crisis_good_list_bytes(&body,&player.take_delta_part(),false)
        })
    }
    CrisisBuyGoods { good_id: String, count: i64, perm: Option<i64> } [Ordinary] => {
        let tables = worker.crisis_tables();
        worker.commit_event_request(uid, now, OP_CRISIS_BUY_GOODS, |player, package| {
            let items = dtnext_rules::crisis::shop::buy(
                &mut player.player, package, &tables, now, false, &good_id, count, perm,
            )?;
            Ok(ShardReply::plain(response::crisis_buy_goods_body(
                &serde_json::to_vec(&items)?, player.take_delta_part().as_bytes(),
            )))
        })
    }
    CrisisGetAllItems {} [Skip] => {
        let tables = worker.crisis_tables();
        worker.commit_event_request(uid, now, OP_CRISIS_GET_ALL_ITEMS, |player, package| {
            let (items, shop, boxes) = dtnext_rules::crisis::v1_get_all_items_live(
                &mut player.player, package, &tables, now,
            )?;
            let shop = serde_json::to_vec(&shop)?;
            let boxes = serde_json::to_vec(&boxes)?;
            Ok(ShardReply::plain(response::crisis_get_all_items_body(
                &serde_json::to_vec(&items)?, &shop, &boxes, player.take_delta_part().as_bytes(),
            )))
        })
    }
    CrisisUnlockMapRank { map_id: String, level: Option<i64> } [Ordinary] => {
        let tables = worker.crisis_tables();
        worker.commit_event_request(uid, now, OP_CRISIS_UNLOCK_MAP_RANK, |player, package| {
            let items = dtnext_rules::crisis::v1_unlock_map_rank_live(
                &mut player.player, package, &tables, now, &map_id, level,
            )?;
            Ok(ShardReply::plain(response::crisis_unlock_map_rank_body(
                &serde_json::to_vec(&items)?, player.take_delta_part().as_bytes(),
            )))
        })
    }
    CrisisUnlockRune { season_id: String, stage_id: Option<String>, rune_ids: Vec<String> } [Ordinary] => {
        let tables = worker.crisis_tables();
        worker.commit_user_request_checked(uid, now, OP_CRISIS_UNLOCK_RUNE, |player, package| {
            dtnext_rules::crisis::v1_unlock_rune_live(
                &mut player.player, &tables, now, &season_id, stage_id.as_deref(), &rune_ids,
            )?;
            if let Some(package) = package {
                dtnext_rules::medal_progress::settle_crisis_v1_medals(
                    &mut player.player, package, now, &tables.v1_season_id(),
                )?;
            }
            Ok(ShardReply::plain(response::crisis_unlock_rune_body(player.take_delta_part().as_bytes())))
        })
    }
    CrisisV2GetInfo {} [Skip] => {
        worker.crisis_v2_rune_request(uid, now, OP_CRISIS_V2_GET_INFO, |player, _, tables| {
            let info = dtnext_rules::crisis::v2_get_info(&mut player.player, tables, now)?;
            let info = serde_json::to_vec(&info)?;
            Ok(ShardReply::plain(response::crisis_v2_get_info_body(
                now, &info, player.take_delta_part().as_bytes(),
            )))
        })
    }
    CrisisV2BattleStart {
        map_id: String,
        rune_slots: Vec<String>,
        squad: serde_json::Value,
        assist: serde_json::Value,
    } [Ordinary] => {
        let battle_id = random_battle_id();
        worker.crisis_v2_rune_request(uid, now, OP_CRISIS_V2_BATTLE_START, |player, _, tables| {
            dtnext_rules::crisis::v2_battle_start_live(
                &mut player.player, tables, now, &map_id, &rune_slots, &squad, &assist, &battle_id,
            )?;
            let id = serde_json::to_vec(&battle_id)?;
            Ok(ShardReply::plain(response::crisis_v2_battle_start_body(
                0, &id, player.take_delta_part().as_bytes(),
            )))
        })
    }
    CrisisV2BattleFinish { encrypted: String, battle_data: serde_json::Value } [Ordinary] => {
        worker.crisis_v2_rune_request(uid, now, OP_CRISIS_V2_BATTLE_FINISH, |player, package, tables| {
            let out = dtnext_rules::crisis::v2_battle_finish(
                &mut player.player, package, tables, now, &encrypted, Some(&battle_data),
            )?;
            let map = serde_json::to_vec(&out.map_id)?;
            let runes = serde_json::to_vec(&out.rune_ids)?;
            let record = serde_json::to_vec(&out.score_record)?;
            let current = serde_json::to_vec(&out.score_current)?;
            let count = serde_json::to_vec(&out.rune_count)?;
            let comment_new = serde_json::to_vec(&out.comment_new)?;
            let comment_old = serde_json::to_vec(&out.comment_old)?;
            Ok(ShardReply::plain(response::crisis_v2_battle_finish_body(
                0, &map, &runes, out.is_new_record, &record, &current, &count,
                &comment_new, &comment_old, out.ts, player.take_delta_part().as_bytes(),
            )))
        })
    }
}

player_operation! {
    CrisisV2GetSnapshot {}
    [Skip] |worker, uid, _now| {
        let player = worker.player_mut(uid).map_err(anyhow_to_shard)?;
        let body = dtnext_rules::crisis::v2_get_snapshot(&mut player.player);
        let simple = serde_json::to_vec(&body["simple"])?;
        let detail = serde_json::to_vec(&body["detail"])?;
        Ok(ShardReply::plain(response::crisis_v2_get_snapshot_body(
            &simple, &detail, player.take_delta_part().as_bytes(),
        )))
    }
}

player_operation! { |worker, uid, now|
    CrisisV2GetGoodList {} [Skip] => {
        let tables = worker.crisis_tables();
        worker.commit_user_request_checked(uid, now, OP_CRISIS_V2_GET_GOOD_LIST, |player, package| {
            dtnext_rules::crisis::v2_check_entry(&mut player.player)?;
            dtnext_rules::crisis::shop::refresh(&mut player.player,package,now,true)?;
            let body = dtnext_rules::crisis::shop::list(
                &mut player.player, package, &tables, now, true,
            )?;
            ShardWorker::crisis_good_list_bytes(&body, &player.take_delta_part(), true)
        })
    }
    CrisisV2BuyGood { good_id: String, count: i64, perm: Option<i64> } [Ordinary] => {
        let tables = worker.crisis_tables();
        worker.commit_event_request(uid, now, OP_CRISIS_V2_BUY_GOOD, |player, package| {
            dtnext_rules::crisis::v2_check_entry(&mut player.player)?;
            let items = dtnext_rules::crisis::shop::buy(
                &mut player.player, package, &tables, now, true, &good_id, count, perm,
            )?;
            let items = serde_json::to_vec(&items)?;
            Ok(ShardReply::plain(response::crisis_v2_buy_good_body(
                &items, player.take_delta_part().as_bytes(),
            )))
        })
    }
    CrisisV2ConfirmMissions { map_id: Option<String>, missions: serde_json::Value } [Ordinary] => {
        let tables = worker.crisis_tables();
        worker.commit_event_request(
            uid,
            now,
            OP_CRISIS_V2_CONFIRM_MISSIONS,
            |player, package| {
                let out = dtnext_rules::crisis::v2_confirm_missions(
                    &mut player.player, package, &tables, now, map_id.as_deref(), &missions,
                )?;
                let rewards = serde_json::to_vec(&out.items)?;
                Ok(ShardReply::plain(response::crisis_v2_confirm_missions_body(
                    &rewards, player.take_delta_part().as_bytes(),
                )))
            },
        )
    }
}

impl ShardWorker {
    // 未导入配置时，规则层仍可返回空赛季或已保存的结算回执。
    fn crisis_tables(&self) -> Arc<dtnext_rules::CrisisTables> {
        self.resources.crisis.clone().unwrap_or_default()
    }

    fn crisis_good_list_bytes(body: &serde_json::Value, part: &str, v2: bool) -> ShardResult {
        let permanent = serde_json::to_vec(&body["permanent"])?;
        let season = serde_json::to_vec(&body["season"])?;
        let progress = serde_json::to_vec(&body["progressGoodList"])?;
        Ok(ShardReply::plain(if v2 {
            response::crisis_v2_get_good_list_body(&permanent, &season, &progress, part.as_bytes())
        } else {
            response::crisis_get_good_list_body(&permanent, &season, &progress, part.as_bytes())
        }))
    }

    pub(crate) fn refresh_crisis_v2(&mut self, uid: &str, now: i64) -> ShardResult<()> {
        let Some(tables) = self.resources.crisis.clone() else {
            return Ok(());
        };
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if !dtnext_rules::crisis::v2_needs_refresh(&mut player.player, &tables, now) {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, OP_CRISIS_V2_GET_INFO, |player, _| {
            dtnext_rules::crisis::v2_refresh(&mut player.player, &tables, now)?;
            Ok(())
        })
    }

    fn crisis_v2_rune_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(
            &mut PlayerWorker,
            Option<&Package>,
            &dtnext_rules::CrisisTables,
        ) -> ShardResult,
    ) -> ShardResult {
        let tables = self.crisis_tables();
        self.commit_staged_request(
            uid,
            |player, package| action(player, package, &tables),
            |worker, staged, mut reply| {
                let previous = &worker
                    .players
                    .get(uid)
                    .expect("crisis player prepared")
                    .player;
                let messages =
                    dtnext_rules::push_refresh::crisis_notices(previous, staged, &tables)?;
                reply.attach_pushes(messages, true)?;
                worker.append_player_result(uid, now, op, staged)?;
                Ok(reply)
            },
        )
    }
}
