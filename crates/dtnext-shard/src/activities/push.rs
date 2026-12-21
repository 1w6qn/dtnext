use serde_json::{Value, json};

use crate::ShardError;

pub(crate) fn medal_finish(medals: &[String]) -> Option<Value> {
    (!medals.is_empty()).then(|| json!({"path": "medalFinish", "payload": {"idList": medals}}))
}

pub(crate) fn merge(body: &mut Value, push: Vec<Value>) -> Result<(), ShardError> {
    if push.is_empty() {
        return Ok(());
    }
    let target = body
        .as_object_mut()
        .ok_or_else(|| ShardError::internal("活动响应不是 JSON 对象"))?
        .entry("pushMessage")
        .or_insert_with(|| Value::Array(Vec::new()));
    let messages = target
        .as_array_mut()
        .ok_or_else(|| ShardError::internal("无效的活动推送列表"))?;
    messages.extend(push);
    Ok(())
}

pub(crate) fn append_encoded(
    push: Option<Vec<u8>>,
    added: impl IntoIterator<Item = Value>,
) -> Result<Option<Vec<u8>>, ShardError> {
    let mut added = added.into_iter().peekable();
    if added.peek().is_none() {
        return Ok(push);
    }
    // 只接收本模块和契约编码器生成的紧凑数组，追加时保留已编码的消息。
    let mut bytes = push.unwrap_or_else(|| b"[]".to_vec());
    if bytes.first() != Some(&b'[') || bytes.pop() != Some(b']') {
        return Err(ShardError::internal("无效的活动推送列表"));
    }
    for message in added {
        if bytes.len() > 1 {
            bytes.push(b',');
        }
        serde_json::to_writer(&mut bytes, &message)?;
    }
    bytes.push(b']');
    Ok(Some(bytes))
}
