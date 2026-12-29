use super::{invalid, write, ACTIVITY_ID};
use dtnext_rules_core::prelude::*;

const PATH: &[&str] = &["invite", "ACTIVITY", ACTIVITY_ID];
const GRANTS: &[&str] = &["dnExt", "arkhub", "acceptedInvitations"];
const MAX_INVITATIONS: usize = 50;
const INDEX: &[&str] = &["dnExt", "arkhub", "hallInvitationIndex"];
const SEND_AT: &[&str] = &["dnExt", "arkhub", "hallInvitationSendAt"];

fn invitation_map(state: &mut PlayerState, path: &[&str]) -> RuleResult<Map<String, Value>> {
    match state.get(path) {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(map)) => Ok(map),
        Some(_) => Err(RuleError::internal(format!(
            "大厅邀请记录格式无效 {}",
            path.join(".")
        ))),
    }
}

pub(super) fn execute(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    action: &str,
    args: &Value,
) -> RuleResult<Value> {
    let constants = package
        .and_then(super::configuration)
        .and_then(|row| row.table("ConstData"))
        .or_internal("集成大厅缺少常量配置")?;
    let ttl = constants
        .i64("InvitationValidityPeriod")
        .filter(|&n| n > 0)
        .or_internal("集成大厅邀请有效期无效")?;

    let mut invites = Invitations::load(state, now, ttl)?;
    let mut result = json!({"result":0});
    match action {
        "refreshHallInvites" => {}
        "receiveHallInvite" => {
            let code = invites.receive(state, constants, now, args)?;
            // 拒收时不写入本次清理的过期记录。
            if code != 0 {
                return Ok(json!({"result":code}));
            }
        }
        "processHallInvite" => result["result"] = json!(invites.process(args, ttl)?),
        "joinInvitedHall" => {
            let room = args["roomId"].as_u64().ok_or_else(invalid)?.to_string();
            if let Some(grant) = invites.grants.remove(&room) {
                result["accepted"] = json!(true);
                result["fromUid"] = grant["uid"].clone();
            } else {
                result["accepted"] = json!(false);
            }
        }
        _ => return Err(invalid()),
    }
    invites.save(state)?;
    Ok(result)
}

fn sender(args: &Value) -> RuleResult<&str> {
    args["fromUid"]
        .as_str()
        .filter(|uid| !uid.is_empty() && uid.len() <= 64)
        .ok_or_else(invalid)
}

struct Invitations {
    entry: Map<String, Value>,
    list: Vec<Value>,
    grants: Map<String, Value>,
}

impl Invitations {
    fn load(state: &mut PlayerState, now: i64, ttl: i64) -> RuleResult<Self> {
        let mut entry = invitation_map(state, PATH)?;
        let mut list = match entry.remove("inviteList") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(list)) => list,
            Some(_) => return Err(RuleError::internal("大厅邀请列表格式无效")),
        };
        list.retain(|row| {
            row["ts"]
                .as_i64()
                .is_some_and(|ts| ts > now.saturating_sub(ttl))
        });
        let mut grants = invitation_map(state, GRANTS)?;
        grants.retain(|_, grant| {
            grant["expires"]
                .as_i64()
                .is_some_and(|expires| expires > now)
        });

        Ok(Self {
            entry,
            list,
            grants,
        })
    }

    fn save(mut self, state: &mut PlayerState) -> RuleResult {
        self.entry
            .insert("newInvite".into(), Value::Bool(!self.list.is_empty()));
        self.entry
            .insert("inviteList".into(), Value::Array(self.list));
        write(state, PATH, Value::Object(self.entry))?;
        write(state, GRANTS, Value::Object(self.grants))
    }

    fn receive(
        &mut self,
        state: &mut PlayerState,
        constants: Record<'_>,
        now: i64,
        args: &Value,
    ) -> RuleResult<i64> {
        let from = sender(args)?;
        if self.entry.get("closeAccept") == Some(&Value::Bool(true)) {
            return Ok(3);
        }
        let cooldown = constants
            .i64("InvitationSendCd")
            .filter(|&n| n > 0)
            .or_internal("集成大厅邀请冷却时间无效")?;
        let mut sent = invitation_map(state, SEND_AT)?;
        sent.retain(|_, ts| {
            ts.as_i64()
                .is_some_and(|ts| ts.saturating_add(cooldown) > now)
        });
        if sent.contains_key(from) {
            return Ok(1);
        }
        if sent.len() >= 256 {
            return Ok(2);
        }
        let room = args["roomId"]
            .as_u64()
            .and_then(|id| u32::try_from(id).ok())
            .filter(|&id| id > 0)
            .ok_or_else(invalid)?;
        // 不复用同一大厅的 idx，避免上一封邀请的重试消费新邀请。
        let previous = self
            .list
            .iter()
            .filter_map(|row| row["idx"].as_i64())
            .max()
            .unwrap_or(0);
        let idx = state
            .get_i64_or_zero(INDEX)
            .max(previous)
            .checked_add(1)
            .filter(|idx| *idx <= i64::from(i32::MAX))
            .or_internal("集成大厅邀请序号超限")?;
        self.list.retain(|row| row["uid"] != from);
        if self.list.len() >= MAX_INVITATIONS {
            return Ok(2);
        }
        self.list
            .push(json!({"uid": from, "idx": idx, "ts": now, "msg": [room.to_string()]}));
        sent.insert(from.to_owned(), json!(now));
        write(state, INDEX, json!(idx))?;
        write(state, SEND_AT, Value::Object(sent))?;

        Ok(0)
    }

    fn process(&mut self, args: &Value, ttl: i64) -> RuleResult<i64> {
        let from = sender(args)?;
        let idx = args["index"].as_i64().ok_or_else(invalid)?;
        let Some(index) = self
            .list
            .iter()
            .position(|row| row["uid"] == from && row["idx"] == idx)
        else {
            return Ok(2);
        };
        let row = self.list.remove(index);
        if args["accept"] != true {
            return Ok(0);
        }
        let room = row["msg"][0].as_str().ok_or_else(invalid)?;
        if !args["roomId"]
            .as_u64()
            .is_some_and(|id| room.parse::<u64>() == Ok(id))
        {
            return Ok(2);
        }
        if self.grants.len() >= MAX_INVITATIONS && !self.grants.contains_key(room) {
            if let Some(first) = self
                .grants
                .iter()
                .min_by_key(|(_, grant)| grant["expires"].as_i64())
                .map(|(key, _)| key.clone())
            {
                self.grants.remove(&first);
            }
        }
        let sent_at = row["ts"].as_i64().expect("retained invitation timestamp");
        self.grants.insert(
            room.to_owned(),
            json!({"uid": from, "expires": sent_at.saturating_add(ttl)}),
        );

        Ok(0)
    }
}
