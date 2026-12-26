use super::*;
use crate::commit::PlayerWrite;
use autochess::AutoChessData;
use dtnext_rules::TemplateShopTables;
use dtnext_store::wal::AppendDurability;
use rooms::{RoomJournal, RoomLock};

mod actions;
mod queries;

struct Command<'a> {
    uid: &'a str,
    now: i64,
    phase_now: i64,
    action: &'a str,
    args: &'a Value,
    legacy: bool,
    data: &'a AutoChessData,
    other_catalogue: Option<&'a AutoChessData>,
    rooms: Option<&'a RoomJournal>,
    template_shop: &'a TemplateShopTables,
    wal_usable: bool,
    battle_id: String,
}

fn activity_id(args: &Value) -> Option<&str> {
    args.get("activityId")
        .or_else(|| args.get("actId"))
        .and_then(Value::as_str)
}

impl ShardWorker {
    pub(in super::super) fn autochess_command(
        &mut self,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
    ) -> ShardResult {
        if let Some(rooms) = self.resources.autochess_rooms.clone() {
            self.finish_autochess_commit(uid, &rooms)?;
        }
        if action == "report" && args["uid"] == uid {
            return Err(RuleError::bad_request("只能举报本局其他同盟成员").into());
        }
        let legacy = if action == "socket" {
            if let Some(left) = self.departed_team(uid, now, args)? {
                return ShardReply::json(&left);
            }
            self.legacy_socket(uid, args)?
        } else {
            let legacy = args["legacySeason"] == true;
            if activity_id(args).is_some_and(|activity| is_legacy_activity(activity) != legacy) {
                return Err(RuleError::bad_request("卫戍协议活动与接口不匹配").into());
            }
            legacy
        };
        let data = if legacy {
            self.resources.autochess_season.clone()
        } else {
            self.resources.autochess.clone()
        }
        .ok_or_else(|| ShardError::unavailable("卫戍协议内容目录不可用"))?;
        if matches!(
            action,
            "assistCandidate" | "systemAssistCandidate" | "getFriendCharAssistList"
        ) {
            return self.assist_query(uid, now, action, args, &data);
        }
        let template_shop = self.resources.template_shop.clone();
        let rooms = self
            .resources
            .autochess_rooms
            .clone()
            .filter(|_| self.store.is_some() || action == "createTeam");
        let wal_usable = self.store.as_ref().is_some_and(ShardStore::wal_usable);
        let battle_id = if action == "startGuideBattle" {
            format!("ac-{uid}-{now}-{:016x}", rand::rngs::OsRng.next_u64())
        } else {
            String::new()
        };
        let other_catalogue = if legacy {
            self.resources.autochess.clone()
        } else {
            self.resources.autochess_season.clone()
        };
        let request = Command {
            uid,
            now,
            phase_now: args["phaseNow"].as_i64().unwrap_or(now),
            action,
            args,
            legacy,
            data: &data,
            other_catalogue: other_catalogue.as_deref(),
            rooms: rooms.as_deref(),
            template_shop: &template_shop,
            wal_usable,
            battle_id,
        };
        request.commit(self)
    }
}

impl Command<'_> {
    fn activity(&self) -> ShardResult<&str> {
        activity_id(self.args).ok_or_else(|| RuleError::bad_request("缺少卫戍协议活动 ID").into())
    }

    fn durability(&self) -> AppendDurability {
        let Self {
            legacy,
            action,
            args,
            rooms,
            ..
        } = *self;
        // 暂离回执会让客户端立即退场。续局、终止和结算也须在回执前固定，
        // 包括未配置联合房间库的单人服务。普通局内操作仍沿用批量刷写。
        let checkpoint = !legacy
            && (action == "quitGame"
                || action == "socket"
                    && matches!(
                        args["command"].as_str(),
                        Some("pause" | "resume" | "quit" | "leave")
                    ));
        if matches!(
            action,
            "createTeam" | "startMatch" | "joinTeam" | "queryMatch" | "getSceneInfo"
        ) || action == "syncInfo" && args.get("serverAddress").is_some()
            || args["command"] == "changeMode"
            || checkpoint
            || action == "settleGame" && (!legacy || rooms.is_some())
        {
            AppendDurability::Sync
        } else {
            AppendDurability::Flush
        }
    }

    fn commit(&self, worker: &mut ShardWorker) -> ShardResult {
        let Self {
            uid,
            now,
            action,
            rooms,
            ..
        } = *self;
        let write = PlayerWrite::new(now, persist::OP_AUTOCHESS, self.durability());
        let mut held = None;
        let result = worker.commit_with_receipt(
            uid,
            write,
            |player, package| self.execute(player, package, &mut held),
            |worker, staged, (mut reply, events)| {
                let rewards = if matches!(
                    action,
                    "buyGood"
                        | "recvAccumulativePrize"
                        | "settleGame"
                        | "multiBattleFinish"
                        | "finishGuideBattle"
                ) {
                    worker.reward_notices(uid, staged, now)?
                } else {
                    Vec::new()
                };
                reply.attach_push_batches(events, rewards, true)?;
                Ok(reply)
            },
        );
        if let (Some(guard), Some(rooms)) = (held, rooms) {
            // WAL 末帧结果不确定时保留待提交记录，待重启校验后再决定发布或丢弃。
            if worker.store.as_ref().is_some_and(ShardStore::wal_usable) {
                let player = worker.player_mut(uid).map_err(anyhow_to_shard)?;
                rooms.finish_room_commit(uid, &mut player.player, Some(guard))?;
            }
        }
        if result.is_ok()
            && matches!(
                action,
                "createTeam"
                    | "joinTeam"
                    | "startMatch"
                    | "queryMatch"
                    | "getSceneInfo"
                    | "multiBattleStart"
                    | "multiBattleFinish"
                    | "syncInfo"
            )
        {
            if let Some(rooms) = rooms {
                rooms.observe_http(uid);
            }
        }
        result
    }
}
