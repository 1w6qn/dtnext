//! 社交关系（好友 / 好友申请 / 星标 / 备注 / 申请冷却）的纯状态机。
//!
//! 跨账号关系由 dtnext-social 持有，玩家分片维护本账号的提醒。
//! 客户端契约与内容包约束：
//! - 接受申请与删除好友均由本状态机双向维护；
//! - 好友申请是「收件箱」语义（to 收到 from 的申请）；
//! - 处理申请只接受 FriendDealEnum 的 REFUSE=0 / ACCEPT=1；
//! - 「对同一好友重复申请」有冷却（官方 gamedata_const.requestSameFriendCd = 14400s）；
//! - 星标好友最多 5 个，非好友 id 静默剔除、重复 id 去重。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 星标好友数量上限（官方 gamedata_const.maxStarFriendNum 实测 5）。
pub const MAX_STAR_FRIENDS: usize = 5;
/// 每日可添加（发起申请）的不同账号数上限（官方 gamedata_const.friendAddUidLimit 实测 100）。
pub const FRIEND_ADD_UID_LIMIT: usize = 100;
/// 对同一账号重复申请好友的冷却秒数（官方 gamedata_const.requestSameFriendCd 实测 14400）。
pub const REQUEST_SAME_FRIEND_CD: i64 = 14_400;
/// 游戏日界：UTC+8 每日 04:00（与 dtnext-rules reset::next_daily_boundary 同口径）。
pub const DAILY_RESET_UTC_OFFSET_SECONDS: i64 = 4 * 3600;

/// 当前游戏日（UTC+8 04:00 日界）的起始时间戳。
pub fn daily_start(now: i64) -> i64 {
    now.saturating_add(DAILY_RESET_UTC_OFFSET_SECONDS)
        .div_euclid(86_400)
        * 86_400
        - DAILY_RESET_UTC_OFFSET_SECONDS
}

/// 一条好友关系（单向行；双向关系 = 两行）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Friend {
    pub uid: String,
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub create_ts: i64,
    #[serde(default)]
    pub star: bool,
}

/// 一条收到的申请。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendRequest {
    pub from: String,
    #[serde(default)]
    pub ts: i64,
}

/// 申请冷却基准（与申请行解耦：申请被处理/撤回后仍保留）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestLog {
    /// 申请接收方。
    pub to: String,
    pub ts: i64,
}

/// 单个账号的社交数据。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerSocial {
    /// 好友行（按成为好友的时间升序）。
    #[serde(default)]
    pub friends: Vec<Friend>,
    /// 收到的好友申请（收件箱）。
    #[serde(default)]
    pub requests: Vec<FriendRequest>,
    /// 对他人发起申请的冷却记录。
    #[serde(default)]
    pub request_log: Vec<RequestLog>,
}

/// 好友编辑的领域拒绝。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocialReject {
    MissingTarget,
    PlayerNotFound,
    Private,
    NotFriends,
    /// 不能向自己发申请。
    SelfRequest,
    /// 对方已是好友。
    AlreadyFriend,
    /// 已有未处理的申请。
    AlreadyRequested,
    /// 冷却中。
    Cooldown { left_secs: i64 },
    /// 任一方好友数量已达上限。
    FriendLimit,
    /// 今日添加的好友账号数已达上限。
    DailyAddLimit,
    /// 处理申请的 action 不属于客户端 FriendDealEnum。
    InvalidAction,
    /// 收件箱中没有这条待处理申请。
    RequestNotFound,
}

impl SocialReject {
    /// 展示文案（写入 400 响应体的 msg）。
    pub fn message(&self) -> String {
        match self {
            SocialReject::MissingTarget => "缺少好友 uid".to_string(),
            SocialReject::PlayerNotFound => "玩家不存在".to_string(),
            SocialReject::Private => "对方不接收好友申请".to_string(),
            SocialReject::NotFriends => "好友关系已解除，请刷新好友列表".to_string(),
            SocialReject::SelfRequest => "不能向自己发送好友请求".to_string(),
            SocialReject::AlreadyFriend => "对方已是你的好友".to_string(),
            SocialReject::AlreadyRequested => "好友请求已发送，请勿重复发送".to_string(),
            SocialReject::Cooldown { left_secs } => {
                let left_min = (*left_secs + 59) / 60;
                format!("申请过于频繁，请 {left_min} 分钟后再试")
            }
            SocialReject::FriendLimit => "好友数量已达上限".to_string(),
            SocialReject::DailyAddLimit => "今日添加好友数量已达上限".to_string(),
            SocialReject::InvalidAction => "无效的好友请求处理操作".to_string(),
            SocialReject::RequestNotFound => "好友请求不存在或已处理".to_string(),
        }
    }
}

/// 全局社交关系状态（players[uid] = 该账号的社交数据）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocialState {
    #[serde(default)]
    pub players: BTreeMap<String, PlayerSocial>,
}

impl SocialState {
    fn player_mut(&mut self, uid: &str) -> &mut PlayerSocial {
        self.players.entry(uid.to_string()).or_default()
    }

    /// 好友行（拷贝；顺序 = 成为好友的时间升序）。
    pub fn friends(&self, uid: &str) -> Vec<Friend> {
        self.players
            .get(uid)
            .map(|player| player.friends.clone())
            .unwrap_or_default()
    }

    /// 好友数量（不克隆好友行）。
    pub fn friend_count(&self, uid: &str) -> usize {
        self.players
            .get(uid)
            .map(|player| player.friends.len())
            .unwrap_or(0)
    }

    /// 今日已发起申请的不同账号数（request_log 每个目标只保留一行，按游戏日 04:00 切日）。
    pub fn today_added_uids(&self, uid: &str, now: i64) -> usize {
        let start = daily_start(now);
        self.players
            .get(uid)
            .map(|player| {
                player
                    .request_log
                    .iter()
                    .filter(|log| log.ts >= start)
                    .count()
            })
            .unwrap_or(0)
    }

    /// 好友 uid 列表（顺序同 friends）。
    pub fn friend_ids(&self, uid: &str) -> Vec<String> {
        self.friends(uid)
            .into_iter()
            .map(|friend| friend.uid)
            .collect()
    }

    /// 是否已是好友。
    pub fn has_friend(&self, uid: &str, friend_uid: &str) -> bool {
        self.players
            .get(uid)
            .map(|player| player.friends.iter().any(|friend| friend.uid == friend_uid))
            .unwrap_or(false)
    }

    /// to 的收件箱里是否有来自 from 的未处理申请。
    pub fn has_request(&self, to: &str, from: &str) -> bool {
        self.players
            .get(to)
            .map(|player| player.requests.iter().any(|request| request.from == from))
            .unwrap_or(false)
    }

    /// 收到的申请（发件人 uid 列表，按时间升序）。
    pub fn requests(&self, uid: &str) -> Vec<String> {
        self.players
            .get(uid)
            .map(|player| {
                player
                    .requests
                    .iter()
                    .map(|request| request.from.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 我发出的、尚未被处理的申请目标（按申请时间升序；已处理/已是好友的不再出现）。
    pub fn sent_request_targets(&self, uid: &str) -> Vec<String> {
        let Some(player) = self.players.get(uid) else {
            return Vec::new();
        };
        let mut logs: Vec<&RequestLog> = player
            .request_log
            .iter()
            .filter(|log| !self.has_friend(uid, &log.to) && self.has_request(&log.to, uid))
            .collect();
        logs.sort_by_key(|log| log.ts);
        let mut out: Vec<String> = Vec::with_capacity(logs.len());
        for log in logs {
            if !out.contains(&log.to) {
                out.push(log.to.clone());
            }
        }
        out
    }

    /// 星标好友（按好友顺序）。
    pub fn stars(&self, uid: &str) -> Vec<String> {
        self.friends(uid)
            .into_iter()
            .filter(|friend| friend.star)
            .map(|friend| friend.uid)
            .collect()
    }

    /// 对某账号的最近一次申请时间（0 = 无记录）。
    pub fn last_request_ts(&self, from: &str, to: &str) -> i64 {
        self.players
            .get(from)
            .and_then(|player| {
                player
                    .request_log
                    .iter()
                    .find(|log| log.to == to)
                    .map(|log| log.ts)
            })
            .unwrap_or(0)
    }

    /// 发送好友申请。
    ///
    /// 校验顺序与参考实现一致：自己 → 已是好友 → 已有未处理申请 → 冷却 → 每日添加数。
    /// 每日添加数按 request_log 的 ts 落在当前游戏日统计（同一目标当天重复申请不重复计数）。
    pub fn send_request(&mut self, from: &str, to: &str, now: i64) -> Result<(), SocialReject> {
        if from == to {
            return Err(SocialReject::SelfRequest);
        }
        if self.has_friend(from, to) {
            return Err(SocialReject::AlreadyFriend);
        }
        if self.has_request(to, from) {
            return Err(SocialReject::AlreadyRequested);
        }
        let last = self.last_request_ts(from, to);
        if REQUEST_SAME_FRIEND_CD > 0 && last > 0 && now - last < REQUEST_SAME_FRIEND_CD {
            return Err(SocialReject::Cooldown {
                left_secs: REQUEST_SAME_FRIEND_CD - (now - last),
            });
        }
        if self.today_added_uids(from, now) >= FRIEND_ADD_UID_LIMIT && last < daily_start(now) {
            return Err(SocialReject::DailyAddLimit);
        }
        let player = self.player_mut(to);
        player.requests.push(FriendRequest {
            from: from.to_string(),
            ts: now,
        });
        let from_player = self.player_mut(from);
        from_player.request_log.retain(|log| log.to != to);
        from_player.request_log.push(RequestLog {
            to: to.to_string(),
            ts: now,
        });
        Ok(())
    }

    /// 处理收到的申请：action=0 拒绝，action=1 双向成为好友。
    ///
    /// 只允许处理收件箱中真实存在的申请；所有校验通过后才修改双方关系与申请。
    /// 任一方好友数量达到其好友位上限时拒绝接受（申请保留，删好友后可再接受）；
    /// 返回处理后的好友数量，供调用方内部使用；原生响应字段为 result。
    pub fn process_request(
        &mut self,
        uid: &str,
        friend_uid: &str,
        action: i64,
        now: i64,
        limits: Option<(usize, usize)>,
    ) -> Result<usize, SocialReject> {
        if !matches!(action, 0 | 1) {
            return Err(SocialReject::InvalidAction);
        }
        if uid == friend_uid {
            return Err(SocialReject::SelfRequest);
        }
        if !self.has_request(uid, friend_uid) {
            return Err(SocialReject::RequestNotFound);
        }
        if action == 1 {
            let (uid_limit, friend_limit) = limits.ok_or(SocialReject::FriendLimit)?;
            if (!self.has_friend(uid, friend_uid) && self.friend_count(uid) >= uid_limit)
                || (!self.has_friend(friend_uid, uid)
                    && self.friend_count(friend_uid) >= friend_limit)
            {
                return Err(SocialReject::FriendLimit);
            }
        }
        let player = self.player_mut(uid);
        player.requests.retain(|request| request.from != friend_uid);
        if action == 1 {
            add_friend_row(player, friend_uid, now);
            let other = self.player_mut(friend_uid);
            add_friend_row(other, uid, now);
            other.requests.retain(|request| request.from != uid);
        }
        Ok(self.friend_count(uid))
    }

    /// 删除好友（双向；同时清掉双方的星标位）。返回是否真的删掉了关系。
    pub fn delete_friend(&mut self, uid: &str, friend_uid: &str) -> bool {
        let mut removed = false;
        if let Some(player) = self.players.get_mut(uid) {
            let before = player.friends.len();
            player.friends.retain(|friend| friend.uid != friend_uid);
            removed |= player.friends.len() != before;
        }
        if let Some(player) = self.players.get_mut(friend_uid) {
            let before = player.friends.len();
            player.friends.retain(|friend| friend.uid != uid);
            removed |= player.friends.len() != before;
        }
        removed
    }

    /// 返回当前是否仍为好友；重复提交同一备注也视为成功。
    pub fn set_alias(&mut self, uid: &str, friend_uid: &str, alias: &str) -> bool {
        let Some(friend) = self.players.get_mut(uid)
            .and_then(|player| player.friends.iter_mut().find(|friend| friend.uid == friend_uid))
        else {
            return false;
        };
        friend.alias = alias.to_string();
        true
    }

    /// 覆盖式设置星标好友：仅好友、去重、按 max_star（官方 maxStarFriendNum）截断。
    ///
    /// 返回实际生效的星标列表（客户端按它渲染）。
    pub fn set_star(&mut self, uid: &str, id_list: &[String], max_star: usize) -> Vec<String> {
        let player = self.player_mut(uid);
        let mut applied: Vec<String> = Vec::new();
        for id in id_list {
            if id.is_empty() || applied.contains(id) {
                continue;
            }
            if applied.len() >= max_star {
                break;
            }
            if !player.friends.iter().any(|friend| &friend.uid == id) {
                continue;
            }
            applied.push(id.clone());
        }
        for friend in player.friends.iter_mut() {
            friend.star = applied.contains(&friend.uid);
        }
        applied
    }

    /// 搜索结果里的好友状态：2 = 已是好友，1 = 我已发申请（对方收件箱里有我），0 = 其它。
    pub fn friend_status(&self, uid: &str, other_uid: &str) -> i64 {
        if self.has_friend(uid, other_uid) {
            return 2;
        }
        if self.has_request(other_uid, uid) {
            return 1;
        }
        0
    }
}

fn add_friend_row(player: &mut PlayerSocial, uid: &str, now: i64) {
    if player.friends.iter().any(|friend| friend.uid == uid) {
        return;
    }
    player.friends.push(Friend {
        uid: uid.to_string(),
        alias: String::new(),
        create_ts: now,
        star: false,
    });
}
