//! 危机合约 V1/V2 的玩家命令、查询和结果事务。

use super::*;

impl ShardWorker {
    /// 危机合约结果收据：先准备/编码，再追加 WAL，最后发布状态。
    /// 收据复用已验证的分区差异编码，重放不重新解释已退市的赛季数据。
    fn crisis_transaction<T>(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult<T>,
    ) -> ShardResult<T> {
        let initial = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let package = self.resources.package.clone();
        let mut staged = PlayerWorker::new(initial, package.clone());
        let reply = action(&mut staged, package.as_deref())?;
        self.append_player_result(uid, now, op, &mut staged.player)?;
        let player = self.players.get_mut(uid).expect("crisis player prepared");
        player.publish_state(staged.player);
        Ok(reply)
    }

    pub(super) fn crisis_get_info(&mut self, uid: &str, now: i64) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_GET_INFO, |player, package| {
            let out = dtnext_rules::crisis::v1_get_info(&mut player.player, package, &tables, now)
                .map_err(ShardError::from)?;
            let data =
                serde_json::to_vec(&out.data).map_err(|e| ShardError::internal(e.to_string()))?;
            Ok(ShardReply::plain(response::crisis_get_info_body(
                out.ts,
                &data,
                player.take_delta_part().as_bytes(),
            )))
        })
    }

    pub(super) fn crisis_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: &str,
        rune: Vec<String>,
        used_assist: bool,
        stage_type: Option<i64>,
        start_ts: Option<i64>,
    ) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        let battle_id = random_battle_id();
        self.crisis_transaction(uid, now, OP_CRISIS_BATTLE_START, |player, _| {
            dtnext_rules::crisis::v1_battle_start_live(
                &mut player.player,
                &tables,
                now,
                stage_id,
                &rune,
                used_assist,
                &battle_id,
                stage_type,
                start_ts,
            )
            .map_err(ShardError::from)?;
            let id =
                serde_json::to_vec(&battle_id).map_err(|e| ShardError::internal(e.to_string()))?;
            Ok(ShardReply::plain(response::crisis_battle_start_body(
                0,
                &id,
                br#""""#,
                player.take_delta_part().as_bytes(),
            )))
        })
    }

    pub(super) fn crisis_battle_finish(&mut self, uid: &str, now: i64, data: &str) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        let season_id = tables.v1_season_id();
        self.crisis_transaction(uid, now, OP_CRISIS_BATTLE_FINISH, |player, package| {
            let out = dtnext_rules::crisis::v1_battle_finish_live(
                &mut player.player,
                &tables,
                now,
                data,
            )
            .map_err(ShardError::from)?;
            if let Some(package) = package.filter(|_| out.cleared) {
                dtnext_rules::medal_progress::settle_crisis_v1_medals(&mut player.player, package, now, &season_id)
                    .map_err(ShardError::from)?;
            }
            let update = serde_json::to_vec(
                &serde_json::json!({
                    "point": {"before": out.before, "after": out.after},
                    "completeness": {"before": out.completeness_before, "after": out.completeness_after},
                    "unlocked": out.unlocked,
                }),
            )
            .map_err(|e| ShardError::internal(e.to_string()))?;
            Ok(ShardReply::plain(response::crisis_battle_finish_body(
                0,
                out.score,
                &update,
                out.ts,
                player.take_delta_part().as_bytes(),
            )))
        })
    }

    pub(super) fn crisis_challenge_reward(
        &mut self,
        uid: &str,
        now: i64,
        season_id: &str,
        task_id: Option<&str>,
        point_id: Option<i64>,
        claim_all: bool,
        stage_type: i64,
    ) -> ShardResult {
        use dtnext_rules::crisis::{StageKind, V1Claim};

        let tables = self.resources.crisis.clone().unwrap_or_default();
        let kind = StageKind::try_from(stage_type).map_err(ShardError::from)?;
        let (op, claim) = match (claim_all, point_id, task_id) {
            (true, _, _) => (OP_CRISIS_CHALLENGE_REWARD_ALL, V1Claim::All),
            (_, Some(point), _) => (OP_CRISIS_CHALLENGE_REWARD_POINT, V1Claim::Point(point)),
            (_, _, Some(task)) => (OP_CRISIS_CHALLENGE_REWARD_TASK, V1Claim::Task(task)),
            _ => return Err(ShardError::from(dtnext_rules::RuleError::bad_request("缺少危机合约 V1 挑战标识"))),
        };
        self.commit_event_request(uid, now, op, |player, package| {
            let out = dtnext_rules::crisis::v1_claim_live(
                &mut player.player, package, &tables, now, season_id, kind, claim,
            )
            .map_err(ShardError::from)?;
            if let Some(package) = package.filter(|_| !out.is_empty()) {
                dtnext_rules::medal_progress::settle_crisis_v1_medals(
                    &mut player.player, package, now, &tables.v1_season_id(),
                ).map_err(ShardError::from)?;
            }
            let items = Self::granted_items_json(&out)?;
            let part = player.take_delta_part();
            Ok(ShardReply::plain(match op {
                OP_CRISIS_CHALLENGE_REWARD_ALL => {
                    response::crisis_challenge_reward_all_body(&items, part.as_bytes())
                }
                OP_CRISIS_CHALLENGE_REWARD_POINT => {
                    response::crisis_challenge_reward_point_body(
                        point_id.expect("point claim"), &items, part.as_bytes(),
                    )
                }
                _ => {
                    let task = serde_json::to_vec(task_id.expect("task claim"))
                        .map_err(|e| ShardError::internal(e.to_string()))?;
                    response::crisis_challenge_reward_task_body(&task, &items, part.as_bytes())
                }
            }))
        })
    }

    pub(super) fn crisis_get_good_list(&mut self, uid: &str, now: i64) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        let package = self.resources.package.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let body = dtnext_rules::crisis::shop::list(
            &mut player.player,
            package.as_deref(),
            &tables,
            now,
            false,
        )
        .map_err(ShardError::from)?;
        Self::crisis_good_list_bytes(&body, &player.take_delta_part(), false)
    }

    pub(super) fn crisis_buy_goods(
        &mut self,
        uid: &str,
        now: i64,
        good_id: &str,
        count: i64,
        perm: Option<i64>,
    ) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.commit_event_request(uid, now, OP_CRISIS_BUY_GOODS, |player, package| {
            let out = dtnext_rules::crisis::shop::buy(
                &mut player.player,
                package,
                &tables,
                now,
                false,
                good_id,
                count,
                perm,
            )
            .map_err(ShardError::from)?;
            Ok(ShardReply::plain(response::crisis_buy_goods_body(
                &Self::granted_items_json(&out.items)?,
                player.take_delta_part().as_bytes(),
            )))
        })
    }

    pub(super) fn crisis_get_all_items(&mut self, uid: &str, now: i64) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.commit_event_request(uid, now, OP_CRISIS_GET_ALL_ITEMS, |player, package| {
            let (items, shop, boxes) = dtnext_rules::crisis::v1_get_all_items_live(
                &mut player.player, package, &tables, now,
            ).map_err(ShardError::from)?;
            let shop = serde_json::to_vec(&shop).map_err(|e| ShardError::internal(e.to_string()))?;
            let boxes = serde_json::to_vec(&boxes).map_err(|e| ShardError::internal(e.to_string()))?;
            Ok(ShardReply::plain(response::crisis_get_all_items_body(
                &Self::granted_items_json(&items)?, &shop, &boxes, player.take_delta_part().as_bytes(),
            )))
        })
    }

    pub(super) fn crisis_unlock_map_rank(&mut self, uid: &str, now: i64, map_id: &str, level: Option<i64>) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.commit_event_request(uid, now, OP_CRISIS_UNLOCK_MAP_RANK, |player, package| {
            let items = dtnext_rules::crisis::v1_unlock_map_rank_live(
                &mut player.player, package, &tables, now, map_id, level,
            ).map_err(ShardError::from)?;
            Ok(ShardReply::plain(response::crisis_unlock_map_rank_body(
                &Self::granted_items_json(&items)?,
                player.take_delta_part().as_bytes(),
            )))
        })
    }

    pub(super) fn crisis_unlock_rune(
        &mut self,
        uid: &str,
        now: i64,
        season_id: &str,
        stage_id: Option<&str>,
        rune_ids: &[String],
    ) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_UNLOCK_RUNE, |player, package| {
            dtnext_rules::crisis::v1_unlock_rune_live(
                &mut player.player,
                &tables,
                now,
                season_id,
                stage_id,
                rune_ids,
            )
            .map_err(ShardError::from)?;
            if let Some(package) = package {
                dtnext_rules::medal_progress::settle_crisis_v1_medals(
                    &mut player.player, package, now, &tables.v1_season_id(),
                ).map_err(ShardError::from)?;
            }
            Ok(ShardReply::plain(response::crisis_unlock_rune_body(
                player.take_delta_part().as_bytes(),
            )))
        })
    }

    pub(super) fn crisis_good_list_bytes(body: &serde_json::Value, part: &str, v2: bool) -> ShardResult {
        let permanent = serde_json::to_vec(&body["permanent"])
            .map_err(|e| ShardError::internal(e.to_string()))?;
        let season =
            serde_json::to_vec(&body["season"]).map_err(|e| ShardError::internal(e.to_string()))?;
        let progress = serde_json::to_vec(&body["progressGoodList"])
            .map_err(|e| ShardError::internal(e.to_string()))?;
        Ok(ShardReply::plain(if v2 {
            response::crisis_v2_get_good_list_body(&permanent, &season, &progress, part.as_bytes())
        } else {
            response::crisis_get_good_list_body(&permanent, &season, &progress, part.as_bytes())
        }))
    }

    pub(super) fn refresh_crisis_v2(&mut self, uid: &str, now: i64) -> std::result::Result<(), ShardError> {
        let Some(tables) = self.resources.crisis.clone() else {
            return Ok(());
        };
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if !dtnext_rules::crisis::v2_needs_refresh(&mut player.player, &tables, now) {
            return Ok(());
        }
        self.crisis_transaction(uid, now, OP_CRISIS_V2_GET_INFO, |player, _| {
            dtnext_rules::crisis::v2_refresh(&mut player.player, &tables, now)
                .map_err(ShardError::from)?;
            Ok(())
        })
    }

    fn crisis_v2_rune_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>, &dtnext_rules::CrisisTables) -> ShardResult,
    ) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.commit_staged_request(
            uid,
            |player, package| action(player, package, &tables),
            |worker, staged, mut reply| {
                let previous = &worker.players.get(uid).expect("crisis player prepared").player;
                let messages = dtnext_rules::push_refresh::crisis_notices(previous, staged, &tables)?;
                if !messages.is_empty() {
                    reply.bytes = crate::response_push::attach(&reply.bytes, messages, true)?.into();
                }
                worker.append_player_result(uid, now, op, staged)?;
                Ok(reply)
            },
        )
    }

    pub(super) fn crisis_v2_get_info(&mut self, uid: &str, now: i64) -> ShardResult {
        self.crisis_v2_rune_request(uid, now, OP_CRISIS_V2_GET_INFO, |player, _, tables| {
            let info = dtnext_rules::crisis::v2_get_info(&mut player.player, tables, now)
                .map_err(ShardError::from)?;
            let info = serde_json::to_vec(&info).map_err(|e| ShardError::internal(e.to_string()))?;
            Ok(ShardReply::plain(response::crisis_v2_get_info_body(
                now,
                &info,
                player.take_delta_part().as_bytes(),
            )))
        })
    }

    pub(super) fn crisis_v2_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        map_id: &str,
        rune_slots: &[String],
        squad: &serde_json::Value,
        assist: &serde_json::Value,
    ) -> ShardResult {
        let battle_id = random_battle_id();
        self.crisis_v2_rune_request(uid, now, OP_CRISIS_V2_BATTLE_START, |player, _, tables| {
            dtnext_rules::crisis::v2_battle_start_live(
                &mut player.player, tables, now, map_id, rune_slots, squad, assist, &battle_id,
            )
            .map_err(ShardError::from)?;
            let id =
                serde_json::to_vec(&battle_id).map_err(|e| ShardError::internal(e.to_string()))?;
            Ok(ShardReply::plain(response::crisis_v2_battle_start_body(
                0,
                &id,
                player.take_delta_part().as_bytes(),
            )))
        })
    }

    pub(super) fn crisis_v2_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        encrypted: &str,
        battle_data: &serde_json::Value,
    ) -> ShardResult {
        self.crisis_v2_rune_request(uid, now, OP_CRISIS_V2_BATTLE_FINISH, |player, package, tables| {
            let out = dtnext_rules::crisis::v2_battle_finish(
                &mut player.player, package, tables, now, encrypted, Some(battle_data),
            )
            .map_err(ShardError::from)?;
            let map = serde_json::to_vec(&out.map_id).unwrap();
            let runes = serde_json::to_vec(&out.rune_ids).unwrap();
            let record = serde_json::to_vec(&out.score_record).unwrap();
            let current = serde_json::to_vec(&out.score_current).unwrap();
            let count = serde_json::to_vec(&out.rune_count).unwrap();
            let comment_new = serde_json::to_vec(&out.comment_new).unwrap();
            let comment_old = serde_json::to_vec(&out.comment_old).unwrap();
            Ok(ShardReply::plain(response::crisis_v2_battle_finish_body(
                0, &map, &runes, out.is_new_record, &record, &current, &count,
                &comment_new, &comment_old, out.ts, player.take_delta_part().as_bytes(),
            )))
        })
    }

    pub(super) fn crisis_v2_get_snapshot(&mut self, uid: &str) -> ShardResult {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let body = dtnext_rules::crisis::v2_get_snapshot(&mut player.player);
        let simple = serde_json::to_vec(&body["simple"]).unwrap();
        let detail = serde_json::to_vec(&body["detail"]).unwrap();
        Ok(ShardReply::plain(response::crisis_v2_get_snapshot_body(
            &simple,
            &detail,
            player.take_delta_part().as_bytes(),
        )))
    }

    pub(super) fn crisis_v2_get_good_list(&mut self, uid: &str, now: i64) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_V2_GET_GOOD_LIST, |player, package| {
            dtnext_rules::crisis::v2_check_entry(&mut player.player).map_err(ShardError::from)?;
            dtnext_rules::crisis::shop::refresh_v2_progress(&mut player.player, &tables, now)
                .map_err(ShardError::from)?;
            let body = dtnext_rules::crisis::shop::list(
                &mut player.player, package, &tables, now, true,
            )
            .map_err(ShardError::from)?;
            Self::crisis_good_list_bytes(&body, &player.take_delta_part(), true)
        })
    }

    pub(super) fn crisis_v2_buy_good(
        &mut self,
        uid: &str,
        now: i64,
        good_id: &str,
        count: i64,
        perm: Option<i64>,
    ) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.commit_event_request(uid, now, OP_CRISIS_V2_BUY_GOOD, |player, package| {
            dtnext_rules::crisis::v2_check_entry(&mut player.player).map_err(ShardError::from)?;
            let items = dtnext_rules::crisis::shop::buy_v2(
                &mut player.player, package, &tables, now, good_id, count, perm,
            )
            .map_err(ShardError::from)?;
            let items = serde_json::to_vec(&items).map_err(|e| ShardError::internal(e.to_string()))?;
            Ok(ShardReply::plain(response::crisis_v2_buy_good_body(
                &items,
                player.take_delta_part().as_bytes(),
            )))
        })
    }

    pub(super) fn crisis_v2_confirm_missions(
        &mut self,
        uid: &str,
        now: i64,
        map_id: Option<&str>,
        missions: serde_json::Value,
    ) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.commit_event_request(
            uid,
            now,
            OP_CRISIS_V2_CONFIRM_MISSIONS,
            |player, package| {
                let out = dtnext_rules::crisis::v2_confirm_missions(
                    &mut player.player,
                    package,
                    &tables,
                    now,
                    map_id,
                    &missions,
                )
                .map_err(ShardError::from)?;
                let rewards = Self::granted_items_json(&out.items)?;
                Ok(ShardReply::plain(response::crisis_v2_confirm_missions_body(
                    &rewards,
                    player.take_delta_part().as_bytes(),
                )))
            },
        )
    }
}
