use dtnext_contract::encode::{self, Part};
use dtnext_rules::{
    sandbox_v2::{self, Action},
    sandbox_v3, RuleError,
};
use serde_json::Value;

use super::{persist, ShardError, ShardReply, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_sandbox_v2(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let resources = self.resources.clone();
        let Some(content) = resources.sandbox_v2.as_ref() else {
            return Ok(());
        };
        self.commit_user_request_checked(uid, now, persist::OP_SANDBOX_V2, |player, package| {
            if let Some(package) = package {
                sandbox_v2::refresh(&mut player.player, package, content, uid, now)
                    .map_err(super::anyhow_to_shard)?;
            }
            Ok(())
        })
    }

    pub(super) fn sandbox_v2_command(
        &mut self,
        uid: &str,
        now: i64,
        action: Action,
        args: &Value,
    ) -> ShardResult {
        let resources = self.resources.clone();
        if matches!(action, Action::ChangeTopic | Action::PinTopic) {
            if let (Some(topic), Some(content)) = (args["topicId"].as_str(), &resources.sandbox_v3)
            {
                if content.contains(topic) {
                    return self.commit_user_request_checked(
                        uid,
                        now,
                        persist::OP_SANDBOX_V3,
                        |player, _| {
                            let response = sandbox_v3::select_topic(
                                &mut player.player,
                                content,
                                topic,
                                action == Action::PinTopic,
                            )
                            .map_err(sandbox_error)?;
                            sandbox_response(response, player)
                        },
                    );
                }
            }
        }
        let content = resources
            .sandbox_v2
            .as_ref()
            .ok_or_else(|| ShardError::unavailable("沙洲遗闻内容不可用"))?;
        let apply = |player: &mut super::player::PlayerWorker, package: Option<&dtnext_data::Package>| {
            let package = package.ok_or_else(|| ShardError::unavailable("沙洲遗闻内容包不可用"))?;
            let response = sandbox_v2::apply(
                &mut player.player,
                package,
                content,
                Some(resources.template_shop.as_ref()),
                uid,
                now,
                action,
                args,
            )
            .map_err(sandbox_error)?;
            sandbox_response(response, player)
        };
        if matches!(action, Action::MonthBattleFinish | Action::GetChallengeReward) {
            self.commit_event_request(uid, now, persist::OP_SANDBOX_V2, apply)
        } else {
            self.commit_user_request_checked(uid, now, persist::OP_SANDBOX_V2, apply)
        }
    }

    pub(super) fn refresh_sandbox_v3(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let resources = self.resources.clone();
        let Some(content) = resources.sandbox_v3.as_ref() else {
            return Ok(());
        };
        self.commit_user_request_checked(uid, now, persist::OP_SANDBOX_V3, |player, _| {
            sandbox_v3::refresh(&mut player.player, content).map_err(super::anyhow_to_shard)?;
            Ok(())
        })
    }

    pub(super) fn sandbox_v3_command(
        &mut self,
        uid: &str,
        now: i64,
        action: sandbox_v3::Action,
        args: &Value,
    ) -> ShardResult {
        let resources = self.resources.clone();
        let content = resources
            .sandbox_v3
            .as_ref()
            .ok_or_else(|| ShardError::unavailable("重启锚点内容不可用"))?;
        self.commit_user_request_checked(uid, now, persist::OP_SANDBOX_V3, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("重启锚点内容包不可用"))?;
            let response = sandbox_v3::apply(
                &mut player.player,
                package,
                content,
                Some(resources.template_shop.as_ref()),
                uid,
                now,
                action,
                args,
            )
            .map_err(|error| {
                if matches!(action, sandbox_v3::Action::BattleFinish) {
                    let stage = error.downcast_ref::<sandbox_v3::FinishStage>()
                        .map_or("other_rules", |stage| stage.0);
                    tracing::warn!(route = "/sandboxPerm/sandboxV3/battleFinish", stage, "sandbox finish rejected");
                }
                sandbox_error(error)
            })?;
            sandbox_response(response, player)
        })
    }
}

fn sandbox_error(error: anyhow::Error) -> ShardError {
    match error.downcast::<RuleError>() {
        Ok(rule) => rule.into(),
        Err(error) => RuleError::bad_request(error.to_string()).into(),
    }
}

fn sandbox_response(response: Value, player: &mut super::player::PlayerWorker) -> ShardResult {
    let response = response
        .as_object()
        .ok_or_else(|| ShardError::internal("生息演算响应必须为对象"))?;
    let encoded = response
        .iter()
        .map(|(key, value)| serde_json::to_vec(value).map(|bytes| (key.as_str(), bytes)))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| ShardError::internal(error.to_string()))?;
    let delta = player.take_delta_part();
    let mut fields: Vec<_> = encoded
        .iter()
        .map(|(key, value)| (*key, Part::Json(value)))
        .collect();
    let push = fields
        .iter()
        .position(|(key, _)| *key == "pushMessage")
        .unwrap_or(fields.len());
    fields.insert(push, ("playerDataDelta", Part::Delta(delta.as_bytes())));
    Ok(ShardReply::plain(encode::body(&fields)))
}
