use crate::{ShardError, ShardReply, ShardResult};
use serde_json::{value::RawValue, Value};
use std::collections::BTreeMap;

impl ShardReply {
    pub(crate) fn attach_pushes(&mut self, mut additions: Vec<Value>, merge: bool) -> ShardResult<()> {
        if additions.is_empty() {
            return Ok(());
        }
        let body = &self.bytes;
        // 保留其余字段（尤其是 playerDataDelta）的原始编码。
        let malformed = |err: serde_json::Error| ShardError::internal(err.to_string());
        let mut fields: BTreeMap<String, &RawValue> =
            serde_json::from_slice(body).map_err(malformed)?;
        let previous = fields.remove("pushMessage");
        if let Some(raw) = previous.filter(|raw| merge && raw.get().trim_start().starts_with('[')) {
            let mut existing: Vec<Value> = serde_json::from_str(raw.get()).map_err(malformed)?;
            for message in additions {
                if !existing.contains(&message) {
                    existing.push(message);
                }
            }
            additions = existing;
        }
        let push = serde_json::value::to_raw_value(&additions).map_err(malformed)?;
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
