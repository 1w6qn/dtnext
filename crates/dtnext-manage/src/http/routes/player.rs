use super::{unknown_route, AdminRequest, Reply};
use crate::backend::Backend;
use crate::http::access::{require_read, Caller};
use crate::http::backend_call;
use crate::http::commands;
use crate::http::gold::{issue_gold_grant, use_gold_grant};
use crate::http::protocol::{json_ok, only_get, only_post, parse_input, ApiError};
use crate::http::queries::partition;
use bytes::Bytes;
use dtnext_ops::backup::BackupOperation;
use hyper::StatusCode;
use serde_json::json;

impl<B: Backend> AdminRequest<'_, B> {
    pub(super) async fn player(
        &self,
        uid: &str,
        resource: &str,
        tail: &[String],
        body: &Bytes,
    ) -> Reply {
        let key = match tail {
            [] => None,
            [key] => Some(key.as_str()),
            _ => return Err(unknown_route()),
        };
        let ctx = &self.state.ctx;
        let backend = &ctx.backend;
        let now = || ctx.clock.server_time_seconds();
        let rid = self.rid;
        match (resource, key) {
            ("friends", None) => {
                self.authorize_read()?;
                self.require_local("ADMIN_FRIENDS_LOCAL_ONLY", "仅本机管理端可查看好友")?;
                let friends = backend_call(backend.friend_list(uid))
                    .await?
                    .ok_or_else(|| ApiError::not_found("本机存档尚无此玩家"))?;
                Ok(json_ok(rid, friends))
            }
            ("friends", Some("edit")) => {
                self.authorize_write()?;
                self.require_local("ADMIN_FRIENDS_LOCAL_ONLY", "仅本机管理端可编辑好友")?;
                let operation = parse_input(body, "好友操作 JSON 无效")?;
                commands::friend_edit(rid, backend.friend_edit(uid, ctx.clock, &operation).await)
            }
            ("lua-console-grant", None) => {
                self.authorize_write()?;
                issue_gold_grant(self.state, uid, rid).await
            }
            ("lua-console-gold", None) => {
                only_post(self.method)?;
                use_gold_grant(self.state, self.headers, uid, body, rid).await
            }
            ("backups", None) => {
                let (_, body) = self.authorize_read_or_write(body)?;
                let operation = match body {
                    None => BackupOperation::List,
                    Some(body) => BackupOperation::Write(parse_input(body, "备份操作请求无效")?),
                };
                commands::reply(
                    rid,
                    backend.operator_backup(uid, now(), operation, rid).await,
                )
            }
            ("mails", Some(action)) => {
                let operation = self.mail_operation(action, body)?;
                commands::reply(rid, backend.operator_mail(uid, now(), operation, rid).await)
            }
            ("replays", Some(key)) => self.replay(uid, key).await,
            ("progress", Some("earned")) => {
                let (caller, body) = self.authorize_read_or_write(body)?;
                let input = body
                    .map(|body| parse_input(body, "需要提交预览返回的存档版本"))
                    .transpose()?;
                if !self.state.local_listener || !caller.is_operator() {
                    return Err(ApiError::new(
                        StatusCode::FORBIDDEN,
                        "ADMIN_EARNED_LOCAL_ONLY",
                        "仅本机管理员可结算已达成进度",
                    ));
                }
                commands::reply(rid, backend.earned_progress(uid, now(), input).await)
            }
            ("squads", Some(id)) => {
                self.authorize_write()?;
                self.require_local("ADMIN_SQUAD_LOCAL_ONLY", "仅本机管理端可编辑编队")?;
                let squad_id = id
                    .parse::<i32>()
                    .ok()
                    .filter(|id| *id >= 0)
                    .ok_or_else(|| ApiError::invalid_param("编队编号无效"))?;
                let edit = parse_input(body, "slots 必须由空槽或干员实例编号组成")?;
                commands::reply(
                    rid,
                    backend
                        .edit_squad(uid, now(), i64::from(squad_id), edit)
                        .await,
                )
            }
            ("stronghold", Some("save")) => {
                let (_, body) = self.authorize_read_or_write(body)?;
                let message = if body.is_some() {
                    "仅本机管理端的管理员可调整卫戍协议存档"
                } else {
                    "仅本机管理端可查看卫戍协议存档"
                };
                self.require_local("ADMIN_STRONGHOLD_LOCAL_ONLY", message)?;
                let edit = body
                    .map(|body| parse_input(body, "无效的卫戍协议存档操作"))
                    .transpose()?;
                let result = backend
                    .stronghold_save(uid, now(), ctx.clock.phase_time_seconds(), edit, rid)
                    .await;
                commands::reply(rid, result)
            }
            ("building", Some("rooms")) => {
                self.authorize_write()?;
                self.require_local("ADMIN_ROOM_LOCAL_ONLY", "仅本机管理端的管理员可调整基建")?;
                let edit = parse_input(body, "基建操作或房间状态无效")?;
                commands::reply(rid, backend.edit_building_room(uid, now(), edit).await)
            }
            ("building", Some("fast-forward")) => {
                self.authorize_write()?;
                let edit = parse_input(body, "基建快进需要 deltaTime（整数秒）")?;
                commands::reply(rid, backend.building_fast_forward(uid, now(), edit).await)
            }
            ("partitions", Some(key)) => {
                only_get(self.method)?;
                partition(self.state, self.headers, uid, key, rid).await
            }
            _ => Err(unknown_route()),
        }
    }

    fn require_local(&self, code: &'static str, message: &str) -> Result<(), ApiError> {
        if self.state.local_listener {
            Ok(())
        } else {
            Err(ApiError::new(StatusCode::FORBIDDEN, code, message))
        }
    }

    fn authorize_read_or_write<'a>(
        &self,
        body: &'a Bytes,
    ) -> Result<(Caller, Option<&'a Bytes>), ApiError> {
        if self.is_read() {
            Ok((require_read(self.state, self.headers)?, None))
        } else {
            Ok((self.authorize_write()?, Some(body)))
        }
    }

    async fn replay(&self, uid: &str, key: &str) -> Reply {
        self.authorize_read()?;
        let (stage, record) = key
            .split_once('~')
            .map_or((key, None), |(stage, id)| (stage, Some(id)));
        if stage.len() > 120
            || stage.is_empty()
            || !stage
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'#'))
            || record.is_some_and(|id| id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(ApiError::invalid_param("关卡编号无效"));
        }
        let replay = backend_call(self.state.ctx.backend.read_replay(uid, key))
            .await?
            .ok_or_else(|| ApiError::not_found("此关卡没有保存作战录像"))?;
        Ok(json_ok(
            self.rid,
            json!({ "stageId": stage, "recordId": record, "battleReplay": replay }),
        ))
    }
}
