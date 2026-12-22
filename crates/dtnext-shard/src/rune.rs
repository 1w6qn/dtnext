use serde_json::to_vec as encode;
use crate::player_ops::activity::Act5D1Action;
use super::*;
use dtnext_rules::mission::ActivityClaim;
use dtnext_rules::rune::{self, StartRequest};

impl ShardWorker {
    fn rune_archive_tables(&self) -> Result<std::sync::Arc<rune::Tables>, ShardError> {
        self.resources.rune_archive.clone().ok_or_else(|| {
            let present = self.resources.package.as_deref().and_then(|pkg|
                pkg.root_record("activity_table", "clz_Torappu_ActivityTable")?
                    .table("Activity")?.dict_record("TypeAct5d1Data", rune::ACTIVITY_ID)
            ).is_some();
            ShardError::unavailable(if present {
                "原包有初代危机合约目录，尚不支持其原生格式；没有套用归档模拟数据"
            } else {
                "当前原包的 Activity.TypeAct5d1Data 没有初代危机合约关卡与奖励目录"
            })
        })
    }

    pub(super) fn act5d1(&mut self, uid: &str, now: i64, action: Act5D1Action) -> ShardResult {
        let tables = self.rune_archive_tables()?;
        match action {
            Act5D1Action::GetInfo { activity_id, keys } => {
                let player = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
                let data = rune::info(player, &tables, now, &activity_id, &keys)?;
                Ok(ShardReply::plain(response::act5d1_get_info_body(&encode(&data)?)))
            }
            Act5D1Action::GetGoodsList { activity_id } => {
                let player = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
                let goods = rune::goods_list(player, &tables, &activity_id)?;
                Ok(ShardReply::plain(response::act5d1_get_goods_list_body(
                    &encode(&goods)?,
                    b"{}",
                )))
            }
            Act5D1Action::BuyRune {
                activity_id,
                stage_id,
                rune_id,
            } => self.commit_rune_archive(uid, now, |staged, _| {
                rune::buy_rune(
                    &mut staged.player,
                    &tables,
                    &activity_id,
                    &stage_id,
                    &rune_id,
                )?;
                Ok(staged.delta_reply(response::act5d1_buy_rune_body))
            }),
            Act5D1Action::BuyGoods {
                activity_id,
                good_id,
                count,
            } => self.commit_rune_archive(uid, now, |staged, package| {
                let item = rune::buy_goods(
                    &mut staged.player,
                    &tables,
                    package,
                    now,
                    &activity_id,
                    &good_id,
                    count,
                )?;
                rune::refresh(&mut staged.player, &tables)?;
                let delta = staged.take_delta_part();
                Ok(ShardReply::plain(response::act5d1_buy_goods_body(
                    &encode(&item)?,
                    delta.as_bytes(),
                )))
            }),
        }
    }

    pub(super) fn refresh_act5d1(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if let Some(tables) = self.resources.rune_archive.clone().filter(|t| t.day().is_some()) {
            self.commit_user_request_checked(uid, now, persist::OP_RUNE_ARCHIVE_COMMIT, |staged, _| {
                rune::refresh(&mut staged.player, &tables)?;
                Ok(())
            })?;
        }
        Ok(())
    }

    pub(super) fn claim_act5d1(
        &mut self,
        uid: &str,
        now: i64,
        claim: ActivityClaim<'_>,
        response: fn(&[u8], &[u8]) -> Vec<u8>,
    ) -> ShardResult {
        let tables = self.rune_archive_tables()?;
        self.commit_rune_archive(uid, now, |staged, _| {
            let items = rune::claim(&mut staged.player, &tables, claim)?;
            let delta = staged.take_delta_part();
            Ok(ShardReply::plain(response(&encode(&items)?, delta.as_bytes())))
        })
    }

    pub(super) fn rune_archive_start(
        &mut self,
        uid: &str,
        now: i64,
        request: &dtnext_contract::request::RuneStartBattleRequest,
    ) -> ShardResult {
        let tables = self.rune_archive_tables()?;
        let battle_id = training_battle_id(now, uid);
        self.commit_rune_archive(uid, now, |staged, _| {
            rune::battle_start(
                &mut staged.player,
                &tables,
                now,
                StartRequest {
                    stage_id: request.stage_id.as_deref(),
                    runes: request.rune.as_deref().unwrap_or_default(),
                    is_practice: request.is_practice.unwrap_or(false),
                    use_practice_ticket: request.use_practice_ticket.unwrap_or(false),
                    squad: &request.squad,
                    assist_friend: &request.assist_friend,
                    is_replay: request.is_replay.unwrap_or(false),
                },
                &battle_id,
            )
            .map_err(ShardError::from)?;
            let delta = staged.take_delta_part();
            let id =
                serde_json::to_vec(&battle_id).map_err(|e| ShardError::internal(e.to_string()))?;
            Ok(ShardReply::plain(response::rune_battle_start_body(
                0,
                &id,
                0,
                0,
                false,
                false,
                delta.as_bytes(),
            )))
        })
    }

    pub(super) fn rune_archive_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: Option<&str>,
    ) -> ShardResult {
        let tables = self.rune_archive_tables()?;
        self.commit_rune_archive(uid, now, |staged, _| {
            let out = rune::battle_finish(&mut staged.player, &tables, now, data)
                .map_err(ShardError::from)?;
            let delta = staged.take_delta_part();
            Ok(ShardReply::plain(response::rune_battle_finish_body(
                out.result,
                0,
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                b"0",
                b"0",
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                false,
                out.score,
                out.from,
                out.to,
                delta.as_bytes(),
            )))
        })
    }

    fn commit_rune_archive(
        &mut self,
        uid: &str,
        now: i64,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_required_request(
            uid, now, persist::OP_RUNE_ARCHIVE_COMMIT, dtnext_store::wal::AppendDurability::Flush,
            "初代危机合约需要可用的持久化日志", action,
        )
    }
}
