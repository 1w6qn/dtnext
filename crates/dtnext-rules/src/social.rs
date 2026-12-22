//! dtnext-social 持有跨账号关系，玩家分片维护本账号的提醒。

use dtnext_rules_core::prelude::*;
use dtnext_data::Kind;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendRules {
    daily_add_uids: usize,
    same_friend_cooldown_secs: Option<i64>,
    pub max_star_friends: Option<usize>,
}

fn clientless_rules() -> FriendRules {
    static RULES: std::sync::OnceLock<FriendRules> = std::sync::OnceLock::new();
    *RULES.get_or_init(|| dtnext_json::from_slice(include_bytes!("../../../data/rule-data/social-no-package.json"))
        .expect("bundled clientless friend rules"))
}

pub fn friend_rules(package: Option<&Package>) -> FriendRules {
    use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
    let Some(package) = package else { return clientless_rules() };
    let root = package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS);
    let class = package.schema.class(GAME_DATA_CLASS);
    let nonnegative = |name: &str| {
        let root = root?;
        if !matches!(class?.field(name)?.kind, Kind::Int(_)) { return None }
        // FlatBuffers 省略默认值 0；缺表、缺字段和非法值不是 0。
        if !root.has(name) { return Some(0) }
        root.i64(name).filter(|n| *n >= 0)
    };
    FriendRules {
        daily_add_uids: friend_add_uid_limit(Some(package)),
        same_friend_cooldown_secs: nonnegative("RequestSameFriendCd"),
        max_star_friends: nonnegative("MaxStarFriendNum").and_then(|n| usize::try_from(n).ok()),
    }
}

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
        char_profession, initial_template_profile,
    };
    use dtnext_rules_core::tables::RARITY_ENUM;
    use serde_json::{Map, json};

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
        let Some(profession) = char_profession(package, &id) else { continue; };
        let grade = Map::from_iter([("evolvePhase".to_owned(), json!(1)), ("level".to_owned(), json!(level))]);
        let Some(build) = initial_template_profile(package, &grade, &id, &id) else { continue; };
        let Some(index) = build.field_i64("defaultSkillIndex")
            .filter(|&index| index >= 0) else { continue; };
        let skin = build.get("skinId");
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
    let Some(package) = package else { return clientless_rules().daily_add_uids; };
    let Some(field) = package.schema.class(GAME_DATA_CLASS).and_then(|class| class.field(FIELD)) else {
        return clientless_rules().daily_add_uids;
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
    #[serde(default)]
    pub friends: Vec<Friend>,
    #[serde(default)]
    pub requests: Vec<FriendRequest>,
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
    InvalidAction,
    RequestNotFound,
    MissingRule,
}

impl SocialReject {
    pub fn message(&self) -> String {
        match self {
            SocialReject::MissingRule => "当前内容包缺少有效的好友规则".to_string(),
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SocialState {
    pub players: BTreeMap<String, PlayerSocial>,
}

impl SocialState {
    fn player_mut(&mut self, uid: &str) -> &mut PlayerSocial {
        self.players.entry(uid.to_string()).or_default()
    }

    pub fn friends(&self, uid: &str) -> &[Friend] {
        self.players
            .get(uid)
            .map(|player| player.friends.as_slice())
            .unwrap_or_default()
    }

    pub fn friend_count(&self, uid: &str) -> usize {
        self.players
            .get(uid)
            .map(|player| player.friends.len())
            .unwrap_or(0)
    }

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

    pub fn friend_ids(&self, uid: &str) -> Vec<String> {
        self.friends(uid)
            .iter()
            .map(|friend| friend.uid.clone())
            .collect()
    }

    pub fn has_friend(&self, uid: &str, friend_uid: &str) -> bool {
        self.players
            .get(uid).is_some_and(|player| player.friends.iter().any(|friend| friend.uid == friend_uid))
    }

    pub fn has_request(&self, to: &str, from: &str) -> bool {
        self.players
            .get(to).is_some_and(|player| player.requests.iter().any(|request| request.from == from))
    }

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

    pub fn sent_request_targets(&self, uid: &str) -> Vec<String> {
        let player = some_or!(self.players.get(uid), return Vec::new());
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

    pub fn stars(&self, uid: &str) -> Vec<String> {
        self.friends(uid)
            .iter()
            .filter(|friend| friend.star)
            .map(|friend| friend.uid.clone())
            .collect()
    }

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
        &self, from: &str, to: &str, now: i64, rules: FriendRules,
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
        let cooldown = rules.same_friend_cooldown_secs.ok_or(SocialReject::MissingRule)?;
        if cooldown > 0 && last > 0 && elapsed < cooldown {
            return Err(SocialReject::Cooldown {
                left_secs: cooldown.saturating_sub(elapsed),
            });
        }
        if self.today_added_uids(from, now) >= rules.daily_add_uids && last < daily_start(now) {
            return Err(SocialReject::DailyAddLimit);
        }
        Ok(())
    }

    pub fn send_request(
        &mut self, from: &str, to: &str, now: i64, rules: FriendRules,
    ) -> Result<(), SocialReject> {
        self.check_send_request(from, to, now, rules)?;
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

    // 任一方满员时保留申请，腾出空位后可以重试。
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
        let mut fields: Vec<_> = kind.map(|ty| serde_json::json!({"name":"FriendAddUidLimit","ty":ty,"slot":4})).into_iter().collect();
        fields.push(serde_json::json!({"name":"RequestSameFriendCd","ty":"int","slot":6}));
        fields.push(serde_json::json!({"name":"MaxStarFriendNum","ty":"int","slot":8}));
        let schema = serde_json::json!({
            "version":1,"classes":{"clz_Torappu_GameDataConsts":fields}
        });
        let mut fbo = [0_u8; 32];
        if valid_root {
            fbo[0..4].copy_from_slice(&16_u32.to_le_bytes());
        }
        fbo[4..14].copy_from_slice(&[10, 0, 16, 0, if value.is_some() { 4 } else { 0 }, 0, 8, 0, 12, 0]);
        fbo[16..20].copy_from_slice(&12_i32.to_le_bytes());
        fbo[20..24].copy_from_slice(&value.unwrap_or(0).to_le_bytes());
        fbo[24..28].copy_from_slice(&180_i32.to_le_bytes());
        fbo[28..32].copy_from_slice(&2_i32.to_le_bytes());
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
        let rules = friend_rules(Some(&package));
        assert_eq!(rules.daily_add_uids, 2);
        assert_eq!(rules.max_star_friends, Some(2));
        assert_eq!(rules.same_friend_cooldown_secs, Some(180));
        let cooldown = rules.same_friend_cooldown_secs.unwrap();
        assert_eq!(state.check_send_request(from, first, now, FriendRules { daily_add_uids: 0, ..rules }), Err(SocialReject::DailyAddLimit));
        assert!(state.send_request(from, first, now, rules).is_ok());
        assert!(state.send_request(from, second, now, rules).is_ok());
        assert_eq!(state.today_added_uids(from, now), 2);
        let unchanged = state.clone();
        let predicted = state.check_send_request(from, third, now, rules);
        assert_eq!(predicted, Err(SocialReject::DailyAddLimit));
        assert_eq!(state.send_request(from, third, now, rules), predicted);
        assert_eq!(state, unchanged);

        assert_eq!(state.send_request(from, first, now, rules), Err(SocialReject::AlreadyRequested));
        assert_eq!(state.process_request(first, from, 0, now, None), Ok(0));
        assert_eq!(state.check_send_request(from, first, now + cooldown - 1, rules),
            Err(SocialReject::Cooldown { left_secs: 1 }));
        assert!(state.send_request(from, first, now + cooldown, rules).is_ok());
        assert_eq!(state.today_added_uids(from, now + cooldown), 2);

        assert_eq!(state.check_send_request(from, third, start + 86_399, rules),
            Err(SocialReject::DailyAddLimit));
        assert_eq!(daily_start(start + 86_400), start + 86_400);
        assert!(state.send_request(from, third, start + 86_400, rules).is_ok());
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
            let rules = friend_rules(Some(&package));
            assert_eq!((rules.daily_add_uids, rules.max_star_friends, rules.same_friend_cooldown_secs), (100, Some(5), Some(14_400)));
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
