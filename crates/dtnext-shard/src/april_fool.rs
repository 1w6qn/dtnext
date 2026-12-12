//! 愚人节活动：校验/响应编码完成后追加分区收据，WAL 成功后发布候选态。
use super::*;
use serde_json::{json, Value};

impl ShardWorker {
    pub(super) fn april_fool_command(
        &mut self,
        uid: &str,
        now: i64,
        family: &str,
        action: &str,
        args: &Value,
    ) -> ShardResult {
        // 重送同一直播结算时，客户端也要拿到首次提交的任务和档案进度。
        let forced: &[&[&str]] = if action == "liveSettle" {
            &[&["aprilFool", "act4fun"]]
        } else {
            &[]
        };
        self.commit_logged_object(
            uid,
            now,
            persist::OP_APRIL_FOOL_COMMIT,
            "愚人节活动写入需要持久化日志",
            "无效的活动响应",
            forced,
            |player, package| {
                // 序号随本次开战一同落 WAL，冻结时钟和进程重启均不会复用已接受的战斗号。
                let sequence = player
                    .get_i64(&["dnExt", "aprilFool", "sequence"])
                    .unwrap_or(0);
                let battle_id = format!("april:{uid}:{sequence}");
                let mut result = dtnext_rules::april_fool::execute(
                    player,
                    package,
                    now,
                    family,
                    action,
                    args,
                    &battle_id,
                )?;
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
                Ok(result)
            },
        )
    }
}
