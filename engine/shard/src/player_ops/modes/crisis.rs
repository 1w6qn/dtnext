use crate::*;
use dtnext_rules::crisis::shop::{Purchase, ShopVersion};
use dtnext_rules::crisis::{StageKind, V1BattleRequest, V1Claim, V2BattleRequest};
use serde_json::to_vec;

pub fn new_v1_battle_id() -> String {
    random_battle_id()
}

player_operation! { |worker, uid, now|
    GetInfo {} [Skip] => {
        let tables = worker.resources.crisis_tables();
        worker.request(uid, now, OP_CRISIS_GET_INFO).commit_action(|player, package| {
            let out = dtnext_rules::crisis::v1_get_info(&mut player.player, package, &tables, now)?;
            let data = to_vec(&out.data)?;
            Ok(player.delta_reply(|delta| response::crisis_get_info_body(out.ts, &data, delta)))
        })
    }
    BattleStart {
        battle_id: String,
        sign: String,
        stage_id: String,
        rune: Vec<String>,
        used_assist: bool,
        stage_type: StageKind,
        start_ts: Option<i64>,
    } [Ordinary] => {
        let tables = worker.resources.crisis_tables();
        worker.request(uid, now, OP_CRISIS_BATTLE_START).commit_action(|player, _| {
            let request = V1BattleRequest {
                stage_id: &stage_id, runes: &rune, used_assist, battle_id: &battle_id,
                stage_type, start_ts,
            };
            dtnext_rules::crisis::v1_battle_start_live(&mut player.player, &tables, now, request)?;
            let battle_id = to_vec(&battle_id)?;
            let sign = to_vec(&sign)?;
            Ok(player.delta_reply(|delta| {
                response::crisis_battle_start_body(&battle_id, &sign, delta)
            }))
        })
    }
    BattleFinish { data: String } [Skip] => {
        let tables = worker.resources.crisis_tables();
        worker.request(uid, now, OP_CRISIS_BATTLE_FINISH).commit_action(|player, package| {
            let out = dtnext_rules::crisis::v1_battle_finish_live(
                &mut player.player, package, &tables, now, &data,
            )?;
            let update = to_vec(&serde_json::json!({
                "point": {"before": out.before, "after": out.after},
                "completeness": {"before": out.completeness_before, "after": out.completeness_after},
                "unlocked": out.unlocked,
            }))?;
            Ok(player.delta_reply(|delta| {
                response::crisis_battle_finish_body(out.score, &update, out.ts, delta)
            }))
        })
    }
    ChallengeReward { season_id: String, stage_type: StageKind, claim: V1Claim } [Ordinary] => {
        let tables = worker.resources.crisis_tables();
        let op = match claim {
            V1Claim::All => OP_CRISIS_CHALLENGE_REWARD_ALL,
            V1Claim::Point(_) => OP_CRISIS_CHALLENGE_REWARD_POINT,
            V1Claim::Task(_) => OP_CRISIS_CHALLENGE_REWARD_TASK,
        };
        worker.request(uid, now, op).commit_events(|player, package| {
            let rewards = dtnext_rules::crisis::v1_claim_live(
                &mut player.player, package, &tables, now, &season_id, stage_type, &claim,
            )?;
            let items = to_vec(&rewards)?;
            let part = player.take_delta_part();
            let delta = part.as_bytes();
            Ok(ShardReply::plain(match claim {
                V1Claim::All => response::crisis_challenge_reward_all_body(&items, delta),
                V1Claim::Point(point) => response::crisis_challenge_reward_point_body(point, &items, delta),
                V1Claim::Task(task) => response::crisis_challenge_reward_task_body(&to_vec(&task)?, &items, delta),
            }))
        })
    }
    GetAllItems {} [Skip] => {
        let tables = worker.resources.crisis_tables();
        worker.request(uid, now, OP_CRISIS_GET_ALL_ITEMS).commit_events(|player, package| {
            let out = dtnext_rules::crisis::v1_get_all_items_live(
                &mut player.player, package, &tables, now,
            )?;
            let shop = to_vec(&out.shop)?;
            let boxes = to_vec(&out.boxes)?;
            let items = to_vec(&out.items)?;
            Ok(player.delta_reply(|delta| {
                response::crisis_get_all_items_body(&items, &shop, &boxes, delta)
            }))
        })
    }
    UnlockMapRank { map_id: String, level: Option<i64> } [Ordinary] => {
        let tables = worker.resources.crisis_tables();
        worker.request(uid, now, OP_CRISIS_UNLOCK_MAP_RANK).commit_events(|player, package| {
            let items = dtnext_rules::crisis::v1_unlock_map_rank_live(
                &mut player.player, package, &tables, now, &map_id, level,
            )?;
            player.json_delta_reply(&items, response::crisis_unlock_map_rank_body)
        })
    }
    UnlockRune { season_id: String, stage_id: Option<String>, rune_ids: Vec<String> } [Ordinary] => {
        let tables = worker.resources.crisis_tables();
        worker.request(uid, now, OP_CRISIS_UNLOCK_RUNE).commit_action(|player, package| {
            dtnext_rules::crisis::v1_unlock_rune_live(
                &mut player.player, package, &tables, now, &season_id, stage_id.as_deref(), &rune_ids,
            )?;
            Ok(player.delta_reply(response::crisis_unlock_rune_body))
        })
    }
}

player_operation! { |worker, uid, now|
    V2GetInfo {} [Skip] => {
        worker.request(uid, now, OP_CRISIS_V2_GET_INFO).commit_crisis_v2(|player, _, tables| {
            let info = dtnext_rules::crisis::v2_get_info(&mut player.player, tables, now)?;
            let info = to_vec(&info)?;
            Ok(player.delta_reply(|delta| response::crisis_v2_get_info_body(now, &info, delta)))
        })
    }
    V2BattleStart {
        map_id: String,
        rune_slots: Vec<String>,
        squad: serde_json::Value,
        assist: serde_json::Value,
    } [Ordinary] => {
        let battle_id = random_battle_id();
        worker.request(uid, now, OP_CRISIS_V2_BATTLE_START).commit_crisis_v2(|player, _, tables| {
            let request = V2BattleRequest {
                map_id: &map_id, rune_slots: &rune_slots, squad: &squad,
                assist: &assist, battle_id: &battle_id,
            };
            dtnext_rules::crisis::v2_battle_start_live(&mut player.player, tables, now, request)?;
            player.json_delta_reply(&battle_id, response::crisis_v2_battle_start_body)
        })
    }
    V2BattleFinish { encrypted: String, battle_data: serde_json::Value } [Ordinary] => {
        worker.request(uid, now, OP_CRISIS_V2_BATTLE_FINISH).commit_crisis_v2(|player, package, tables| {
            let out = dtnext_rules::crisis::v2_battle_finish(
                &mut player.player, package, tables, now, &encrypted, Some(&battle_data),
            )?;
            Ok(ShardReply::plain(response::crisis_v2_battle_finish_body(
                &to_vec(&out.map_id)?,
                &to_vec(&out.rune_ids)?,
                out.is_new_record,
                &to_vec(&out.score_record)?,
                &to_vec(&out.score_current)?,
                &to_vec(&out.rune_count)?,
                &to_vec(&out.comment_new)?,
                &to_vec(&out.comment_old)?,
                out.ts,
                player.take_delta_part().as_bytes(),
            )))
        })
    }
    V2ConfirmMissions { map_id: Option<String>, missions: serde_json::Value } [Ordinary] => {
        let tables = worker.resources.crisis_tables();
        worker.request(uid, now, OP_CRISIS_V2_CONFIRM_MISSIONS).commit_events(|player, package| {
            let out = dtnext_rules::crisis::v2_confirm_missions(
                &mut player.player, package, &tables, now, map_id.as_deref(), &missions,
            )?;
            player.json_delta_reply(&out.items, response::crisis_v2_confirm_missions_body)
        })
    }
}

player_operation! {
    V2GetSnapshot {}
    [Skip] |worker, uid, _now| {
        let player = worker.player_mut(uid).map_err(anyhow_to_shard)?;
        let snapshot = dtnext_rules::crisis::v2_get_snapshot(&mut player.player);
        let simple = to_vec(&snapshot.simple)?;
        let detail = to_vec(&snapshot.detail)?;
        Ok(player.delta_reply(|delta| {
            response::crisis_v2_get_snapshot_body(&simple, &detail, delta)
        }))
    }
}

player_operation! { |uid, now|
    GetGoodList {} [Ordinary] => crisis_good_list(ShopVersion::V1);
    V2GetGoodList {} [Skip] => crisis_good_list(ShopVersion::V2);
    BuyGoods { good_id: String, count: i64, perm: Option<i64> } [Ordinary] =>
        crisis_buy(ShopVersion::V1, Purchase { good_id, count, perm });
    V2BuyGood { good_id: String, count: i64, perm: Option<i64> } [Ordinary] =>
        crisis_buy(ShopVersion::V2, Purchase { good_id, count, perm });
}

impl crate::resources::ShardResources {
    // 未导入配置时，规则层仍可返回空赛季或已保存的结算回执。
    fn crisis_tables(&self) -> Arc<dtnext_rules::CrisisTables> {
        self.crisis.clone().unwrap_or_default()
    }
}

impl ShardWorker {
    fn crisis_good_list(&mut self, uid: &str, now: i64, version: ShopVersion) -> ShardResult {
        let (operation, encode) = match version {
            ShopVersion::V1 => (
                persist::OP_CRISIS_GET_GOOD_LIST,
                response::crisis_get_good_list_body,
            ),
            ShopVersion::V2 => (
                OP_CRISIS_V2_GET_GOOD_LIST,
                response::crisis_v2_get_good_list_body,
            ),
        };
        let tables = self.resources.crisis_tables();
        self.request(uid, now, operation).commit_action(|player, package| {
            let list = dtnext_rules::crisis::shop::list(
                &mut player.player,
                package,
                &tables,
                now,
                version,
            )?;
            let permanent = to_vec(&list.permanent)?;
            let season = to_vec(&list.season)?;
            let progress = to_vec(&list.progress)?;
            Ok(player.delta_reply(|delta| encode(&permanent, &season, &progress, delta)))
        })
    }

    fn crisis_buy(
        &mut self,
        uid: &str,
        now: i64,
        version: ShopVersion,
        purchase: Purchase,
    ) -> ShardResult {
        let (operation, encode) = match version {
            ShopVersion::V1 => (OP_CRISIS_BUY_GOODS, response::crisis_buy_goods_body),
            ShopVersion::V2 => (OP_CRISIS_V2_BUY_GOOD, response::crisis_v2_buy_good_body),
        };
        let tables = self.resources.crisis_tables();
        self.request(uid, now, operation).commit_events(|player, package| {
            let items = dtnext_rules::crisis::shop::buy(
                &mut player.player,
                package,
                &tables,
                now,
                version,
                purchase,
            )?;
            player.json_delta_reply(&items, encode)
        })
    }

}

impl crate::commit::PlayerRequest<'_> {
    fn commit_crisis_v2(
        self,
        action: impl FnOnce(
            &mut PlayerWorker,
            Option<&Package>,
            &dtnext_rules::CrisisTables,
        ) -> ShardResult,
    ) -> ShardResult {
        self.commit_with(|receipt, player, package| {
            let tables = receipt.resources().crisis_tables();
            let mut reply = action(player, package, &tables)?;
            let messages = dtnext_rules::push_refresh::crisis_notices(
                receipt.previous(), &mut player.player, &tables,
            )?;
            reply.attach_pushes(messages, true)?;
            Ok(reply)
        })
    }
}
