//! 初代危机合约的分片提交。
use super::*;
use dtnext_rules::mission::ActivityClaim;
use dtnext_rules::rune::{self, StartRequest};
use serde_json::{json, Value};

const PARTITIONS: [&str; 6] = [
    "activity",
    "dnExt",
    "inventory",
    "mission",
    "skin",
    "status",
];

impl ShardWorker {
    pub(super) fn act5d1(&mut self, uid: &str, now: i64, action: Act5D1Action) -> ShardResult {
        let tables = self.resources.rune_archive.clone();
        match action {
            Act5D1Action::GetInfo { activity_id, keys } => {
                let player = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
                let data = rune::info(player, &tables, now, &activity_id, &keys)?;
                Self::tower_bytes(response::act5d1_get_info_body(&encode(&data)?))
            }
            Act5D1Action::GetGoodsList { activity_id } => {
                let player = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
                let goods = rune::goods_list(player, &tables, &activity_id)?;
                Self::tower_bytes(response::act5d1_get_goods_list_body(
                    &encode(&goods)?,
                    b"{}",
                ))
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
                let delta = staged.take_delta_part();
                Self::tower_bytes(response::act5d1_buy_rune_body(delta.as_bytes()))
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
                Self::tower_bytes(response::act5d1_buy_goods_body(
                    &encode(&item)?,
                    delta.as_bytes(),
                ))
            }),
        }
    }

    pub(super) fn refresh_act5d1(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let tables = self.resources.rune_archive.clone();
        if tables.day().is_some() {
            self.commit_rune_archive(uid, now, |staged, _| {
                rune::refresh(&mut staged.player, &tables)?;
                Self::tower_bytes(Vec::new())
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
        let tables = self.resources.rune_archive.clone();
        self.commit_rune_archive(uid, now, |staged, _| {
            let items = rune::claim(&mut staged.player, &tables, claim)?;
            let delta = staged.take_delta_part();
            Self::tower_bytes(response(&encode(&items)?, delta.as_bytes()))
        })
    }

    pub(super) fn rune_archive_start(
        &mut self,
        uid: &str,
        now: i64,
        request: &dtnext_contract::request::RuneStartBattleRequest,
    ) -> ShardResult {
        let tables = self.resources.rune_archive.clone();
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
            Self::tower_bytes(response::rune_battle_start_body(
                0,
                &id,
                0,
                0,
                false,
                false,
                delta.as_bytes(),
            ))
        })
    }

    pub(super) fn rune_archive_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: Option<&str>,
    ) -> ShardResult {
        let tables = self.resources.rune_archive.clone();
        self.commit_rune_archive(uid, now, |staged, _| {
            let out = rune::battle_finish(&mut staged.player, &tables, now, data)
                .map_err(ShardError::from)?;
            let delta = staged.take_delta_part();
            Self::tower_bytes(response::rune_battle_finish_body(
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
            ))
        })
    }

    fn commit_rune_archive(
        &mut self,
        uid: &str,
        now: i64,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(uid, action, |worker, staged, reply| {
            let current = worker.players.get_mut(uid).expect("player was prepared");
            let parts = persist::changed_partitions_for(&mut current.player, staged, PARTITIONS);
            if !parts.is_empty() {
                let payload = encode(&json!({"runeArchiveVersion": 1, "partitions": parts}))?;
                let store = worker
                    .store
                    .as_mut()
                    .ok_or_else(|| ShardError::unavailable("初代危机合约需要可用的持久化日志"))?;
                store
                    .append_checked(now, uid, persist::OP_RUNE_ARCHIVE_COMMIT, &payload)
                    .map_err(anyhow_to_shard)?;
            }
            Ok(reply)
        })
    }
}

fn encode(value: &impl serde::Serialize) -> Result<Vec<u8>, ShardError> {
    serde_json::to_vec(value).map_err(|error| ShardError::internal(error.to_string()))
}

pub(super) fn replay(state: &mut PlayerState, payload: &Value) -> Result<()> {
    anyhow::ensure!(
        payload.get("runeArchiveVersion").and_then(Value::as_i64) == Some(1),
        "unknown rune archive receipt version"
    );
    let parts = payload
        .get("partitions")
        .and_then(Value::as_object)
        .context("missing rune archive partitions")?;
    anyhow::ensure!(
        parts.keys().all(|key| PARTITIONS.contains(&key.as_str())),
        "invalid rune archive partition"
    );
    let mut prepared = state.fork();
    for (key, value) in parts {
        anyhow::ensure!(value.is_object(), "invalid rune archive partition shape");
        prepared.set_value(&[key], value.clone())?;
    }
    *state = prepared;
    Ok(())
}
