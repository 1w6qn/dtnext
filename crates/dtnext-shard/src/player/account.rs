use super::PlayerWorker;
use crate::{ShardReply, ShardResult};

impl PlayerWorker {
    pub(crate) fn social_point_reply(
        &mut self,
        count: i64,
        encode: fn(&[u8], &[u8]) -> Vec<u8>,
    ) -> ShardResult {
        let rewards = if count > 0 {
            serde_json::json!([{"id": "SOCIAL_PT", "type": "SOCIAL_PT", "count": count}])
        } else {
            serde_json::json!([])
        };
        self.json_delta_reply(&rewards, encode)
    }

    pub(crate) fn json_delta_reply(
        &mut self,
        field: &(impl serde::Serialize + ?Sized),
        encode: fn(&[u8], &[u8]) -> Vec<u8>,
    ) -> ShardResult {
        let json = serde_json::to_vec(field)?;
        Ok(ShardReply::plain(encode(&json, self.take_delta_part().as_bytes())))
    }
}
