use crate::{ShardError, ShardReply, ShardResult};
use serde_json::{value::RawValue, Value};
use std::collections::BTreeMap;

impl ShardReply {
    pub(crate) fn attach_pushes(&mut self, additions: Vec<Value>, merge: bool) -> ShardResult<()> {
        self.attach_push_batches(additions, Vec::new(), merge)
    }

    pub(crate) fn attach_push_batches(
        &mut self,
        events: Vec<Value>,
        rewards: Vec<Value>,
        merge: bool,
    ) -> ShardResult<()> {
        if events.is_empty() && rewards.is_empty() {
            return Ok(());
        }
        let body = &self.bytes;
        // 保留其余字段（尤其是 playerDataDelta）的原始编码。
        let malformed = |err: serde_json::Error| ShardError::internal(err.to_string());
        let mut fields: BTreeMap<String, &RawValue> =
            serde_json::from_slice(body).map_err(malformed)?;
        let previous = fields.remove("pushMessage");
        let mut messages = previous
            .filter(|raw| merge && raw.get().trim_start().starts_with('['))
            .map(|raw| serde_json::from_str::<Vec<Value>>(raw.get()))
            .transpose()
            .map_err(malformed)?;
        // 首批消息保留原顺序和重复项，只有合入既有数组时才去重。
        for batch in [events, rewards] {
            if batch.is_empty() {
                continue;
            }
            if let Some(existing) = &mut messages {
                for message in batch {
                    if !existing.contains(&message) {
                        existing.push(message);
                    }
                }
            } else {
                messages = Some(batch);
            }
        }
        let push = serde_json::value::to_raw_value(&messages).map_err(malformed)?;
        fields.insert("pushMessage".to_owned(), &push);
        let mut encoded = Vec::with_capacity(
            body.len()
                .saturating_add(push.get().len())
                .saturating_add(16),
        );
        serde_json::to_writer(&mut encoded, &fields).map_err(malformed)?;
        self.bytes = encoded.into();
        Ok(())
    }
}
