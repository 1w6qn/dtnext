use super::{unknown_route, AdminRequest, Reply};
use crate::backend::Backend;
use crate::http::access::Caller;
use crate::http::backend_call;
use crate::http::protocol::{parse_input, ApiError};
use dtnext_ops::backup::BackupOperation;
use hyper::StatusCode;
use serde_json::json;

impl<B: Backend> AdminRequest<'_, B> {
    pub(super) async fn player(
        &self,
        uid: &str,
        resource: &str,
        key: Option<&str>,
        body: &[u8],
    ) -> Reply {
        let ctx = &self.state.ctx;
        let backend = &ctx.backend;
        let now = || ctx.clock.server_time_seconds();
        let rid = self.rid;
        match (resource, key) {
            ("timeline", None) => self.timeline(uid).await,
            ("friends", None) => {
                self.authorize_read()?;
                self.require_local("ADMIN_FRIENDS_LOCAL_ONLY", "仅本机管理端可查看好友")?;
                let friends = backend_call(backend.friend_list(uid))
                    .await?
                    .ok_or_else(|| ApiError::not_found("本机存档尚无此玩家"))?;
                self.ok(friends)
            }
            ("friends", Some("edit")) => {
                self.authorize_write()?;
                self.require_local("ADMIN_FRIENDS_LOCAL_ONLY", "仅本机管理端可编辑好友")?;
                let operation = parse_input(body, "好友操作 JSON 无效")?;
                backend
                    .friend_edit(uid, ctx.clock, &operation)
                    .await
                    .map_err(ApiError::delivery)?
                    .map_err(ApiError::invalid_param)?;
                self.ok(json!({"saved": true}))
            }
            ("lua-console-grant", None) => self.issue_gold_grant(uid).await,
            ("lua-console-gold", None) => self.use_gold_grant(uid, body).await,
            ("backups", None) => {
                let (_, body) = self.authorize_read_or_write(body)?;
                let operation = match body {
                    None => BackupOperation::List,
                    Some(body) => BackupOperation::Write(parse_input(body, "备份操作请求无效")?),
                };
                self.receipt(backend.operator_backup(uid, now(), operation, rid).await)
            }
            ("mails", Some(action)) => {
                let operation = self.mail_operation(action, body)?;
                self.receipt(backend.operator_mail(uid, now(), operation, rid).await)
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
                self.receipt(backend.earned_progress(uid, now(), input).await)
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
                self.receipt(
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
                self.receipt(result)
            }
            ("building", Some("rooms")) => {
                self.authorize_write()?;
                self.require_local("ADMIN_ROOM_LOCAL_ONLY", "仅本机管理端的管理员可调整基建")?;
                let edit = parse_input(body, "基建操作或房间状态无效")?;
                self.receipt(backend.edit_building_room(uid, now(), edit).await)
            }
            ("building", Some("fast-forward")) => {
                self.authorize_write()?;
                let edit = parse_input(body, "基建快进需要 deltaTime（整数秒）")?;
                self.receipt(backend.building_fast_forward(uid, now(), edit).await)
            }
            ("partitions", Some(key)) => self.partition(uid, key).await,
            _ => Err(unknown_route()),
        }
    }

    fn authorize_read_or_write<'a>(
        &self,
        body: &'a [u8],
    ) -> Result<(Caller<'_>, Option<&'a [u8]>), ApiError> {
        if self.is_read() {
            Ok((self.authorize_read()?, None))
        } else {
            Ok((self.authorize_write()?, Some(body)))
        }
    }

    async fn timeline(&self, uid: &str) -> Reply {
        use dtnext_ops::control::timeline::{Path, TimelineQuery, TimelineSource};
        self.authorize_read()?;
        let q = &self.query;
        let seq = |name| q.parse::<u64>(name, "历史序号必须是非负整数");
        let text = |name| q.nonblank(name).map(str::to_owned);
        let path = match (q.nonblank("partition"), q.get("path")) {
            (None, raw) => raw.map(str::parse::<Path>).transpose(),
            (Some(key), None) if q.get("at").is_some() => Path::partition(key.to_owned()).map(Some),
            _ => Err("partition 仅用于查询指定序号的分区，不能与 path 同时使用"),
        }
        .map_err(ApiError::invalid_param)?;
        let item_id = text("itemId");
        let operation = text("operation");
        let source = q.get("source").map(str::parse::<TimelineSource>).transpose()
            .map_err(ApiError::invalid_param)?;
        let list_only = item_id.is_some() || operation.is_some() || source.is_some();
        let query = match (seq("seq")?, seq("from")?, seq("to")?, seq("at")?, path) {
            (Some(seq), None, None, None, None) if !list_only => TimelineQuery::Event(seq),
            (None, Some(from), Some(to), None, path) if !list_only && from <= to => {
                TimelineQuery::Diff { from, to, path }
            }
            (None, None, None, Some(seq), Some(path)) if !list_only => {
                TimelineQuery::At { seq, path }
            }
            (None, None, None, None, path) => {
                TimelineQuery::List { item_id, operation, path, source }
            }
            _ => return Err(ApiError::invalid_param(
                "请单独查询事件序号、起止序号（from ≤ to）、历史序号与分区或路径，或组合列表筛选条件",
            )),
        };
        let result = backend_call(self.state.ctx.backend.timeline(uid, query))
            .await?
            .map_err(ApiError::invalid_param)?
            .ok_or_else(|| ApiError::not_found("玩家不存在"))?;
        self.ok(result)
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
        self.ok(json!({ "stageId": stage, "recordId": record, "battleReplay": replay }))
    }
}
