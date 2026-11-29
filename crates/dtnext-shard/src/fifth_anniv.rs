use bytes::Bytes;
use dtnext_rules::fifth_anniv;
use serde_json::Value;

use super::{anyhow_to_shard, persist, response, ShardError, ShardReply, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_fifth_anniv(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if !fifth_anniv::needs_refresh(&mut player.player, &package, now) {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_FIFTH_ANNIV, |player, _| {
            fifth_anniv::refresh(&mut player.player, &package, now)?;
            Ok(ShardReply {
                bytes: Bytes::new(),
                gzip: false,
            })
        })?;
        Ok(())
    }

    pub(super) fn fifth_anniv(
        &mut self,
        uid: &str,
        now: i64,
        path: &str,
        body: &Value,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_FIFTH_ANNIV, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("慈悲灯塔内容包不可用"))?;
            let seed = rand::random::<u64>();
            let fields = fifth_anniv::handle(&mut player.player, package, now, path, body, seed)?;
            let delta = player.take_delta_part();
            let bytes = encode(path, &fields, delta.as_bytes())?;
            let bytes = super::activity_push::attach(&mut player.player, bytes,
                |path| matches!(path, "exploreUnlock" | "exploreUnlockNewStage"))?;
            Ok(ShardReply {
                bytes: Bytes::from(bytes),
                gzip: false,
            })
        })
    }
}

fn encode(path: &str, fields: &Value, delta: &[u8]) -> Result<Vec<u8>, ShardError> {
    let field = |key: &str| {
        fields
            .get(key)
            .ok_or_else(|| ShardError::internal(format!("慈悲灯塔响应缺少 {key}")))
    };
    let json = |key: &str| {
        serde_json::to_vec(field(key)?).map_err(|error| ShardError::internal(error.to_string()))
    };
    let reward_encoder = match path {
        "/mainline/enterCharVoiceRecord" => {
            Some(response::fifth_anniv_archive_enter_body as fn(&[u8], &[u8]) -> Vec<u8>)
        }
        "/mainline/confirmCharVoiceRecordReward" => {
            Some(response::fifth_anniv_archive_claim_body as _)
        }
        "/explore/confirmMission" => Some(response::fifth_anniv_explore_single_body as _),
        "/explore/confirmMissionList" => Some(response::fifth_anniv_explore_all_body as _),
        _ => None,
    };
    if let Some(encode) = reward_encoder {
        return Ok(encode(&json("reward")?, delta));
    }
    Ok(match path {
        "/explore/selectInitGroup" => response::fifth_anniv_explore_init_body(delta),
        "/explore/selectTargetChoice" => response::fifth_anniv_explore_target_body(delta),
        "/explore/confirmPassTarget" => response::fifth_anniv_explore_pass_body(delta),
        "/explore/settleGame" => response::fifth_anniv_explore_settle_body(delta),
        "/explore/giveUpGame" => response::fifth_anniv_explore_give_up_body(delta),
        "/explore/selectEventChoice" => response::fifth_anniv_explore_event_body(
            field("success")?
                .as_bool()
                .ok_or_else(|| ShardError::internal("探索结果状态无效"))?,
            &json("abilitiesDelta")?,
            &json("choiceChose")?,
            delta,
        ),
        _ => return Err(ShardError::internal("未知慈悲灯塔响应")),
    })
}
