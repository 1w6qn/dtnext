use dtnext_rules::{RuleError, enemy_duel};
use serde_json::{Value, json};

use super::{PlayerWorker, ShardError, ShardResult, ShardWorker, anyhow_to_shard, persist};

const SEQUENCE: &[&str] = &["dnExt", "enemyDuel", "sequence"];

impl ShardWorker {
    pub(super) fn refresh_enemy_duel(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if self.resources.package.is_none() {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_ENEMY_DUEL, |player, package| {
            enemy_duel::refresh(&mut player.player, package, now)?;
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn enemy_duel_command(
        &mut self,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
    ) -> ShardResult {
        if action == "mode" {
            let activity_id = required_string(args, "activityId")?;
            let mode_id = required_string(args, "modeId")?;
            let package = self.resources.package.clone();
            let player = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
            let mode = enemy_duel::mode(player, package.as_deref(), now, activity_id, mode_id)?;
            let brief = dtnext_rules::social_profile(player, uid);
            return Self::tower_bytes(encode(&json!({ "mode": mode, "playerBrief": brief }))?);
        }

        self.commit_user_request_checked(uid, now, persist::OP_ENEMY_DUEL, |player, package| {
            let result = if matches!(action, "singleBattleStart" | "multiBattleStart") {
                let sequence = player.player.get_i64(SEQUENCE).unwrap_or_default();
                let next = sequence
                    .checked_add(1)
                    .ok_or_else(|| ShardError::internal("争锋频道战斗序号超限"))?;
                let battle_id = format!("enemyDuel:{uid}:{next}");
                let mut patched_args = args.clone();
                let map = patched_args
                    .as_object_mut()
                    .ok_or_else(|| RuleError::bad_request("无效的争锋频道请求"))?;
                map.insert("battleId".into(), json!(battle_id));
                let result =
                    enemy_duel::execute(&mut player.player, package, now, action, &patched_args)?;
                if result.get("battleId").and_then(Value::as_str) == Some(battle_id.as_str()) {
                    player
                        .player
                        .set_value(SEQUENCE, json!(next))
                        .map_err(anyhow_to_shard)?;
                }
                result
            } else {
                enemy_duel::execute(&mut player.player, package, now, action, args)?
            };
            if action == "recordMulti" {
                return Self::tower_bytes(encode(&result)?);
            }
            Self::tower_bytes(reply_with_delta(player, result)?)
        })
    }
}

fn required_string<'a>(args: &'a Value, name: &str) -> Result<&'a str, ShardError> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("缺少争锋频道参数 {name}")).into())
}

fn encode(value: &Value) -> Result<Vec<u8>, ShardError> {
    serde_json::to_vec(value).map_err(|error| ShardError::internal(error.to_string()))
}

fn reply_with_delta(player: &mut PlayerWorker, mut result: Value) -> Result<Vec<u8>, ShardError> {
    let fields = result
        .as_object_mut()
        .ok_or_else(|| ShardError::internal("无效的争锋频道响应"))?;
    let delta = dtnext_json::from_str(&format!("{{{}}}", player.take_delta_part()))
        .map_err(|error| ShardError::internal(error.to_string()))?;
    fields.insert("playerDataDelta".into(), delta);
    let push = dtnext_rules::system_push::take_activity(&mut player.player, |path| path == "enemyDuelUnlockMode")?;
    crate::activities::push::merge(&mut result, push)?;
    encode(&result)
}
