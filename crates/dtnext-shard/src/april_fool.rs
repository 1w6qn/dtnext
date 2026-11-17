//! 愚人节活动：校验/响应编码完成后追加分区收据，WAL 成功后发布候选态。
use super::*;
use serde_json::{json, Map, Value};

impl ShardWorker {
    pub(super) fn april_fool_command(
        &mut self,
        uid: &str,
        now: i64,
        family: &str,
        action: &str,
        args: &Value,
    ) -> ShardResult {
        let state = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let mut staged = PlayerWorker::new(state, self.package.clone());
        // 序号随本次开战一同落 WAL，冻结时钟和进程重启均不会复用已接受的战斗号。
        let sequence = staged
            .player
            .get_i64(&["dnExt", "aprilFool", "sequence"])
            .unwrap_or(0);
        let battle_id = format!("april:{uid}:{sequence}");
        let mut result = dtnext_rules::april_fool::execute(
            &mut staged.player,
            self.package.as_deref(),
            now,
            family,
            action,
            args,
            &battle_id,
        )
        .map_err(ShardError::from)?;
        if action == "battleFinish" {
            // 所有族的结算基类均为 DefaultFinishBattleResponse；派生字段保留覆盖值。
            for (key, value) in json!({"result":0,"apFailReturn":0,"itemReturn":[],"rewards":[],
                "unusualRewards":[],"overrideRewards":[],"additionalRewards":[],
                "diamondMaterialRewards":[],"furnitureRewards":[],"goldScale":1,"expScale":1,
                "firstRewards":[],"unlockStages":[],"pryResult":[],"alert":[],"suggestFriend":false})
                .as_object().unwrap() {
                result.as_object_mut().ok_or_else(|| ShardError::internal("无效的活动响应"))?
                    .entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        let keys: Vec<_> = staged
            .player
            .persist_dirty_partitions()
            .into_iter()
            .map(str::to_owned)
            .collect();
        let current = self.players.get_mut(uid).expect("april player prepared");
        let mut partitions = Map::new();
        for key in keys {
            let value = staged.player.get(&[&key]);
            if value != current.player.get(&[&key]) {
                if let Some(value) = value {
                    partitions.insert(key, value);
                }
            }
        }
        let delta = staged.take_delta_part();
        let delta: Value = serde_json::from_str(&format!("{{{delta}}}"))
            .map_err(|error| ShardError::internal(error.to_string()))?;
        result
            .as_object_mut()
            .ok_or_else(|| ShardError::internal("无效的活动响应"))?
            .insert("playerDataDelta".to_owned(), delta);
        let bytes =
            serde_json::to_vec(&result).map_err(|error| ShardError::internal(error.to_string()))?;
        if !partitions.is_empty() {
            let payload =
                serde_json::to_vec(&json!({"aprilFoolVersion":1,"partitions":partitions}))
                    .map_err(|error| ShardError::internal(error.to_string()))?;
            self.store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("愚人节活动写入需要持久化日志"))?
                .append_checked(now, uid, persist::OP_APRIL_FOOL_COMMIT, &payload)
                .map_err(anyhow_to_shard)?;
        }
        let current = self.players.get_mut(uid).expect("april player prepared");
        current.player = staged.player;
        current.cache = None;
        current.building_cache = None;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }
}

pub(super) fn replay(state: &mut PlayerState, payload: &Value) -> Result<()> {
    anyhow::ensure!(
        payload.get("aprilFoolVersion").and_then(Value::as_i64) == Some(1),
        "unknown april receipt version"
    );
    let parts = payload
        .get("partitions")
        .and_then(Value::as_object)
        .context("missing april partitions")?;
    let mut staged = state.fork();
    for (key, value) in parts {
        // 与现场提交相同的结果分区；不使用当前内容包/时钟重新抽素材或发奖励。
        staged.set_value(&[key], value.clone())?;
    }
    *state = staged;
    Ok(())
}
