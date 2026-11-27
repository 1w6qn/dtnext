use dtnext_contract::encode::{self, Part};
use dtnext_rules::{
    RuleError,
    sandbox_v2::{self, Action},
};
use serde_json::Value;

use super::{ShardError, ShardResult, ShardWorker, persist};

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
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn sandbox_v2_command(
        &mut self,
        uid: &str,
        now: i64,
        action: Action,
        args: &Value,
    ) -> ShardResult {
        let resources = self.resources.clone();
        let content = resources
            .sandbox_v2
            .as_ref()
            .ok_or_else(|| ShardError::unavailable("沙洲遗闻内容不可用"))?;
        self.commit_user_request_checked(uid, now, persist::OP_SANDBOX_V2, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("沙洲遗闻内容包不可用"))?;
            let response = sandbox_v2::apply(
                &mut player.player,
                package,
                content,
                resources.template_shop.as_deref(),
                uid,
                now,
                action,
                args,
            )
            .map_err(|error| match error.downcast::<RuleError>() {
                Ok(rule) => ShardError::from(rule),
                Err(error) => ShardError::from(RuleError::bad_request(error.to_string())),
            })?;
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
            Self::tower_bytes(encode::body(&fields))
        })
    }
}
