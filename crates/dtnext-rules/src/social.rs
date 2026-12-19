//! dtnext-social 持有跨账号关系，玩家分片维护本账号的提醒。

use dtnext_data::{Kind, Package};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 星标好友数量上限（官方 gamedata_const.maxStarFriendNum 实测 5）。
pub const MAX_STAR_FRIENDS: usize = 5;
/// 旧包没有该字段时，保留既有的每日不同申请对象上限。
const LEGACY_FRIEND_ADD_UID_LIMIT: usize = 100;

/// An explicitly non-player loan roster for the local service's empty directory.
#[derive(Default)]
pub struct LocalQuestAssistCatalog {
    pub display_limit: usize,
    pub professions: BTreeMap<String, Vec<serde_json::Value>>,
}

pub const LOCAL_QUEST_ASSIST_PREFIX: &str = "dtnext-quest-assist:";

pub fn local_quest_assist_catalog(package: Option<&Package>) -> LocalQuestAssistCatalog {
    use dtnext_rules_core::character::{
        CHARACTER_TABLE, CHARS_CONTAINER, GAME_DATA_CLASS, GAME_DATA_TABLE,
        assist_char_profession, initial_template_profile,
    };
    use dtnext_rules_core::tables::RARITY_ENUM;
    use serde_json::{Map, Value, json};

    let Some(package) = package else { return LocalQuestAssistCatalog::default(); };
    let display_limit = package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .and_then(|root| root.i64("MaxSquadAssistDisplayNum"))
        .and_then(|limit| usize::try_from(limit).ok())
        .unwrap_or(0);
    if display_limit == 0 { return LocalQuestAssistCatalog::default(); }
    let mut catalog = LocalQuestAssistCatalog { display_limit, professions: BTreeMap::new() };
    let mut ids = package.keys(CHARACTER_TABLE, CHARS_CONTAINER).unwrap_or_default();
    ids.sort_unstable();
    for id in ids.into_iter().filter(|id| id.starts_with("char_")) {
        let Some(definition) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &id) else { continue; };
        if definition.bool("IsNotObtainable") == Some(true)
            || definition.i64("Rarity").and_then(|n| package.enum_name(RARITY_ENUM, n)) != Some("TIER_4")
        {
            continue;
        }
        let Some(level) = definition.list("Phases").and_then(|phases| phases.table(1))
            .and_then(|phase| phase.i64("MaxLevel")).filter(|&level| level > 0) else { continue; };
        let Some(profession) = assist_char_profession(package, &id) else { continue; };
        // Keep these loans at the first promotion, with a normal initial skill
        // and without a module. They are not copies of any player's build.
        let grade = Map::from_iter([("evolvePhase".to_owned(), json!(1)), ("level".to_owned(), json!(level))]);
        let Some(build) = initial_template_profile(package, &grade, &id, &id) else { continue; };
        let Some(index) = build.get("defaultSkillIndex").and_then(Value::as_i64)
            .filter(|&index| index >= 0) else { continue; };
        let skin = build.get("skinId").cloned().unwrap_or(Value::Null);
        let unit = json!({
            "charId":id, "skinId":skin, "skills":build.get("skills"), "mainSkillLvl":1,
            "skillIndex":index, "evolvePhase":1, "level":level, "favorPoint":0, "potentialRank":0,
            "crisisRecord":{}, "crisisV2Record":{}, "currentEquip":null, "equip":build.get("equip"),
        });
        catalog.professions.entry(profession).or_default().push(json!({
            "uid":format!("{LOCAL_QUEST_ASSIST_PREFIX}{id}"), "nickName":"DTNext 本机演练助战",
            "nickNumber":"", "serverName":"", "level":1, "avatar":null, "secretary":id,
            "secretarySkinId":skin, "secretarySkinSp":false, "lastOnlineTime":0,
            "recentVisited":false, "isFriend":false, "isStarFriend":false, "canRequestFriend":false,
            "assistSlotIndex":0, "assistCharList":[unit],
        }));
    }
    catalog
}

pub fn friend_add_uid_limit(package: Option<&Package>) -> usize {
    use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
    const FIELD: &str = "FriendAddUidLimit";
    let Some(package) = package else { return LEGACY_FRIEND_ADD_UID_LIMIT; };
    let Some(field) = package.schema.class(GAME_DATA_CLASS).and_then(|class| class.field(FIELD)) else {
        return LEGACY_FRIEND_ADD_UID_LIMIT;
    };
    if !matches!(field.kind, Kind::Int(_)) {
        return 0;
    }
    // 槽位省略与显式 0 都不放行新的申请对象；缺根记录/非法值同样关闭。
    package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .and_then(|record| record.i64(FIELD))
        .and_then(|value| usize::try_from(value).ok())
        .unwrap_or(0)
}
/// 对同一账号重复申请好友的冷却秒数（官方 gamedata_const.requestSameFriendCd 实测 14400）。
pub const REQUEST_SAME_FRIEND_CD: i64 = 14_400;

pub use crate::reset::latest_game_day_start as daily_start;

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendRequest {
    pub from: String,
    #[serde(default)]
    pub ts: i64,
}

/// 申请冷却基准（与申请行解耦：申请被处理/撤回后仍保留）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestLog {
    pub to: String,
    pub ts: i64,
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocialReject {
    MissingTarget,
    PlayerNotFound,
    Private,
    NotFriends,
    SelfRequest,
    AlreadyFriend,
    AlreadyRequested,
    Cooldown { left_secs: i64 },
    FriendLimit,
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocialState {
    #[serde(default)]
    pub players: BTreeMap<String, PlayerSocial>,
}

impl SocialState {
    fn player_mut(&mut self, uid: &str) -> &mut PlayerSocial {
        self.players.entry(uid.to_string()).or_default()
    }

    pub fn friends(&self, uid: &str) -> Vec<Friend> {
        self.players
            .get(uid)
            .map(|player| player.friends.clone())
            .unwrap_or_default()
    }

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

    /// 展示层和实际申请共用关系检查。同一目标当天重试不重复占用额度。
    pub fn check_send_request(
        &self, from: &str, to: &str, now: i64, daily_limit: usize,
    ) -> Result<(), SocialReject> {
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
        let elapsed = now.saturating_sub(last);
        if REQUEST_SAME_FRIEND_CD > 0 && last > 0 && elapsed < REQUEST_SAME_FRIEND_CD {
            return Err(SocialReject::Cooldown {
                left_secs: REQUEST_SAME_FRIEND_CD.saturating_sub(elapsed),
            });
        }
        if self.today_added_uids(from, now) >= daily_limit && last < daily_start(now) {
            return Err(SocialReject::DailyAddLimit);
        }
        Ok(())
    }

    pub fn send_request(
        &mut self, from: &str, to: &str, now: i64, daily_limit: usize,
    ) -> Result<(), SocialReject> {
        self.check_send_request(from, to, now, daily_limit)?;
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

    /// action 为 0 拒绝、1 双向加好友。任一方满员则保留申请，腾出空位后可重试。
    /// 返回好友数供内部使用，原生响应使用 result。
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

    /// 返回覆盖后实际生效的星标列表，供客户端渲染。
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

#[cfg(test)]
mod friend_request_tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            for file in ["game.fbo", "manifest.json", "schema.json"] {
                let _ = std::fs::remove_file(self.0.join(file));
            }
            let _ = std::fs::remove_dir(&self.0);
        }
    }

    fn limit_fixture(kind: Option<&str>, value: Option<i32>, valid_root: bool) -> (Scratch, Package) {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = Scratch(std::env::temp_dir().join(format!(
            "dtnext-friend-request-limit-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed),
        )));
        std::fs::create_dir(&dir.0).unwrap();
        let schema = kind.map(|ty| serde_json::json!({"name":"FriendAddUidLimit","ty":ty,"slot":4}));
        let schema = serde_json::json!({
            "version":1,"classes":{"clz_Torappu_GameDataConsts":schema.into_iter().collect::<Vec<_>>()}
        });
        let mut fbo = [0_u8; 20];
        if valid_root {
            fbo[0..4].copy_from_slice(&12_u32.to_le_bytes());
        }
        fbo[4..10].copy_from_slice(&[6, 0, 8, 0, if value.is_some() { 4 } else { 0 }, 0]);
        fbo[12..16].copy_from_slice(&8_i32.to_le_bytes());
        fbo[16..20].copy_from_slice(&value.unwrap_or(0).to_le_bytes());
        std::fs::write(dir.0.join("game.fbo"), fbo).unwrap();
        std::fs::write(dir.0.join("manifest.json"), r#"{"tables":[{"name":"gamedata_const","file":"game.fbo"}]}"#).unwrap();
        std::fs::write(dir.0.join("schema.json"), schema.to_string()).unwrap();
        let package = Package::open(&dir.0).unwrap();
        (dir, package)
    }

    #[test]
    fn friend_request_limit_uses_content_and_fails_closed_on_invalid_new_field() {
        assert_eq!(friend_add_uid_limit(None), 100);
        for (kind, val, valid_root, expected) in [
            (None, None, true, 100),
            (Some("int"), Some(2), true, 2),
            (Some("int"), Some(0), true, 0),
            (Some("int"), None, true, 0),
            (Some("int"), Some(-1), true, 0),
            (Some("bool"), Some(1), true, 0),
            (Some("int"), Some(2), false, 0),
        ] {
            let (_scratch, package) = limit_fixture(kind, val, valid_root);
            assert_eq!(friend_add_uid_limit(Some(&package)), expected, "{kind:?} {val:?}");
        }
    }

    #[test]
    fn friend_request_checks_quota_cooldown_retries_and_game_day_reset() {
        let (from, first, second, third) = ("fixture1", "fixture2", "fixture3", "fixture4");
        let start = daily_start(1_800_000_000);
        let now = start + 1;
        let mut state = SocialState::default();
        let (_scratch, package) = limit_fixture(Some("int"), Some(2), true);
        let limit = friend_add_uid_limit(Some(&package));
        assert_eq!(limit, 2);
        assert_eq!(state.check_send_request(from, first, now, 0), Err(SocialReject::DailyAddLimit));
        assert!(state.send_request(from, first, now, limit).is_ok());
        assert!(state.send_request(from, second, now, limit).is_ok());
        assert_eq!(state.today_added_uids(from, now), 2);
        let unchanged = state.clone();
        let predicted = state.check_send_request(from, third, now, limit);
        assert_eq!(predicted, Err(SocialReject::DailyAddLimit));
        assert_eq!(state.send_request(from, third, now, limit), predicted);
        assert_eq!(state, unchanged);

        assert_eq!(state.send_request(from, first, now, limit), Err(SocialReject::AlreadyRequested));
        assert_eq!(state.process_request(first, from, 0, now, None), Ok(0));
        assert_eq!(state.check_send_request(from, first, now + REQUEST_SAME_FRIEND_CD - 1, limit),
            Err(SocialReject::Cooldown { left_secs: 1 }));
        assert!(state.send_request(from, first, now + REQUEST_SAME_FRIEND_CD, limit).is_ok());
        assert_eq!(state.today_added_uids(from, now + REQUEST_SAME_FRIEND_CD), 2);

        assert_eq!(state.check_send_request(from, third, start + 86_399, limit),
            Err(SocialReject::DailyAddLimit));
        assert_eq!(daily_start(start + 86_400), start + 86_400);
        assert!(state.send_request(from, third, start + 86_400, limit).is_ok());
        assert_eq!(state.today_added_uids(from, start + 86_400), 1);
    }

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE and DTNEXT_REGRESSION_LEGACY_PACKAGE"]
    fn friend_request_limit_reads_old_and_current_official_packages() {
        for (env, expected_slot) in [
            ("DTNEXT_REGRESSION_PACKAGE", 256),
            ("DTNEXT_REGRESSION_LEGACY_PACKAGE", 254),
        ] {
            let path = std::env::var_os(env).unwrap_or_else(|| panic!("set {env} to the required package"));
            let package = Package::open_tables(path, &["gamedata_const", "building_data"]).unwrap();
            assert_eq!(friend_add_uid_limit(Some(&package)), 100);
            let root = package.root_record("gamedata_const", "clz_Torappu_GameDataConsts").unwrap();
            let class = package.schema.class("clz_Torappu_GameDataConsts").unwrap();
            assert_eq!(class.field("FriendAddUidLimit").unwrap().slot, expected_slot);
            assert_eq!(root.i64("BaseMaxFriendNum"), Some(115));
            assert_eq!(root.i64("MaxSquadAssistDisplayNum"), Some(9));
            assert_eq!(dtnext_rules_core::character::assist_rarity_limit(Some(&package)), [4, -1, -1]);
            let mut player = dtnext_state::PlayerState::default_minimal();
            assert_eq!(crate::meeting_board::friend_limit(Some(&package), &mut player), 115);
            assert_eq!(crate::meeting_board::unlocked_assist_slots(&mut player), 0);
            for (level, limit) in [(1, 125), (2, 135), (3, 150)] {
                let data = serde_json::json!({
                    "building":{"roomSlots":{"fixture":{"roomId":"MEETING", "level":level}}}
                });
                let mut player = dtnext_state::PlayerState::from_save_str(&data.to_string()).unwrap();
                assert_eq!(crate::meeting_board::friend_limit(Some(&package), &mut player), limit);
                assert_eq!(crate::meeting_board::unlocked_assist_slots(&mut player), level);
            }
        }
    }
}
