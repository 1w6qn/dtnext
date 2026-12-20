use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use dtnext_social::FriendEdit;
use serde_json::{json, Value};

use super::{read_partition_control, PartitionRead, RouterBackend};

pub(super) fn parse_edit(uid: &str, operation: &Value) -> Result<FriendEdit, &'static str> {
    let action = operation["action"].as_str().ok_or("缺少好友操作")?;
    let target = operation["target"].as_str().filter(|id| {
        !id.is_empty() && id.len() <= 64
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    }).ok_or("好友 UID 格式错误")?;
    if uid == target {
        return Err("不能操作自己的好友关系");
    }
    let target = target.to_owned();
    match action {
        "send" => Ok(FriendEdit::Send(target)),
        "accept" => Ok(FriendEdit::Accept(target)),
        "reject" => Ok(FriendEdit::Reject(target)),
        "delete" => Ok(FriendEdit::Delete(target)),
        "alias" => {
            let alias = operation["alias"].as_str().filter(|alias| {
                alias.chars().count() <= 32 && !alias.chars().any(char::is_control)
            }).ok_or("备注最多 32 字，不能包含控制字符")?;
            Ok(FriendEdit::Alias { target, alias: alias.to_owned() })
        }
        _ => Err("不支持的好友操作"),
    }
}

impl RouterBackend {
    pub(super) async fn friend_list_view(&self, uid: &str) -> Value {
        let (friends, incoming, outgoing) = self.social.read(|graph| {
            (graph.friends(uid).to_vec(), graph.requests(uid), graph.sent_request_targets(uid))
        });
        let ids: BTreeSet<_> = friends.iter().map(|friend| &friend.uid)
            .chain(&incoming).chain(&outgoing).collect();
        // 昵称是可选展示字段。读取超时仍可按 UID 操作所有关系。
        let mut names = BTreeMap::new();
        let _ = tokio::time::timeout(Duration::from_millis(750), async {
            for id in ids.into_iter().take(120) {
                let Ok(PartitionRead { bytes: Some(bytes), .. }) = read_partition_control(
                    self.controls.handle_for(id), id, "status", None, None,
                ).await else {
                    continue;
                };
                if let Some(name) = dtnext_json::from_slice::<Value>(&bytes).ok()
                    .and_then(|status| status["nickName"].as_str().map(str::trim)
                        .filter(|name| !name.is_empty()).map(str::to_owned))
                {
                    names.insert(id.as_str(), name);
                }
            }
        }).await;
        let rows: Vec<_> = friends.iter().map(|friend| json!({
            "uid": friend.uid, "name": names.get(friend.uid.as_str()), "alias": friend.alias, "star": friend.star
        })).collect();
        let peer = |id: &String| json!({"uid": id, "name": names.get(id.as_str())});
        let mut view = json!({"uid": uid});
        view["friends"] = Value::Array(rows);
        view["incoming"] = Value::Array(incoming.iter().map(peer).collect());
        view["outgoing"] = Value::Array(outgoing.iter().map(peer).collect());
        view
    }
}
