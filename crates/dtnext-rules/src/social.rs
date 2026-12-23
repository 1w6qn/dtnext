//! dtnext-social 持有跨账号关系，玩家分片维护本账号的提醒。

use dtnext_rules_core::prelude::*;
use dtnext_data::Kind;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Default)]
pub struct FriendRules {
    daily_add_uids: Option<usize>,
    same_friend_cooldown_secs: Option<i64>,
    pub max_star_friends: Option<usize>,
}

pub fn friend_rules(package: Option<&Package>) -> FriendRules {
    use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
    let Some(package) = package else { return FriendRules::default() };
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
        daily_add_uids: nonnegative("FriendAddUidLimit").and_then(|n| usize::try_from(n).ok()),
        same_friend_cooldown_secs: nonnegative("RequestSameFriendCd"),
        max_star_friends: nonnegative("MaxStarFriendNum").and_then(|n| usize::try_from(n).ok()),
    }
}

/// Stable roster period in the content table's local-day schedule.
pub fn quest_assist_epoch(package: &Package, now: i64) -> Option<i64> {
    use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
    use dtnext_rules_core::reset::GAME_RESET_UTC_OFFSET_SECONDS;
    const SLOT_CLASS: &str = "clz_Torappu_GameDataConsts_CharAssistRefreshTimeState";
    let root = package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?;
    let schedule = root.list("CharAssistRefreshTime")?;
    let row_schema = package.schema.class(SLOT_CLASS)?;
    if schedule.is_empty()
        || !matches!(row_schema.field("Hour")?.kind, Kind::Int(_))
        || !matches!(row_schema.field("Minute")?.kind, Kind::Int(_))
    {
        return None;
    }
    let mut slots = Vec::with_capacity(schedule.len());
    for row in schedule.records() {
        // FlatBuffers omit the zero-valued minute, but a malformed value is
        // not a midnight/default refresh.
        let hour = if row.has("Hour") { row.i64("Hour")? } else { 0 };
        let minute = if row.has("Minute") { row.i64("Minute")? } else { 0 };
        if !(0..24).contains(&hour) || !(0..60).contains(&minute) {
            return None;
        }
        slots.push(hour * 3_600 + minute * 60);
    }
    if slots.len() != schedule.len() { return None; }
    slots.sort_unstable();
    if slots.windows(2).any(|pair| pair[0] == pair[1]) { return None; }
    let local = now.saturating_add(GAME_RESET_UTC_OFFSET_SECONDS);
    let day = local.div_euclid(86_400);
    let slot = slots.partition_point(|&sec| sec <= local.rem_euclid(86_400));
    let count = i64::try_from(slots.len()).ok()?;
    // Ordinals advance by one at either boundary, including the last
    // window of the prior civil day. No player state or RNG is rerolled.
    Some(day.saturating_mul(count).saturating_add(i64::try_from(slot).ok()? - 1))
}

pub const ASSIST_PROFESSIONS: [&str; 8] = [
    "PIONEER", "WARRIOR", "TANK", "SNIPER", "CASTER", "MEDIC", "SUPPORT", "SPECIAL",
];

#[derive(Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuestRefresh {
    rotation: u64,
    last_refresh: Option<i64>,
    consecutive: u32,
    allow_ask: i64,
    last_battle: Option<String>,
    quest_seen: bool,
}

#[derive(Eq, PartialEq)]
pub struct QuestAssistPlan {
    before: QuestRefresh,
    after: QuestRefresh,
    ask: bool,
    squad: Option<String>,
    pub rotation: usize,
    excluded: BTreeSet<String>,
}

pub fn quest_assist_plan(
    state: &mut PlayerState, pkg: Option<&Package>, now: i64, ask: bool, squad: Option<&str>,
) -> RuleResult<QuestAssistPlan> {
    use crate::ext::ext_read;
    let excluded = crate::quest::squad_operator_ids(state, squad)?.into_iter().collect();
    let before: QuestRefresh = ext_read(state, &["socialAssist", "quest"])?.unwrap_or_default();
    let battle: Option<String> = ext_read(state, &["socialAssistLastBattle"])?;
    let mut after = before.clone();
    if after.quest_seen && after.last_battle != battle {
        after.rotation = after.rotation.wrapping_add(1);
    }
    after.last_battle = battle;
    after.quest_seen = true;
    if ask && now >= after.allow_ask {
        if after.last_refresh.is_none_or(|ts| now.saturating_sub(ts) >= 600) {
            after.consecutive = 0;
        }
        // Preserve the local manual refresh policy; CharAssistRefreshTime describes scheduled rotation only.
        let cooldown = (3_i64 << after.consecutive.min(5)).min(60);
        after.allow_ask = now.saturating_add(cooldown);
        after.consecutive = after.consecutive.saturating_add(1);
        after.last_refresh = Some(now);
        after.rotation = after.rotation.wrapping_add(1);
    }
    let epoch = pkg.and_then(|p| quest_assist_epoch(p, now));
    let rotation = (after.rotation as usize).wrapping_add(epoch.unwrap_or_default() as usize);
    Ok(QuestAssistPlan { before, after, ask, squad: squad.map(str::to_owned), rotation, excluded })
}

pub fn assist_slots(profile: &Value) -> impl Iterator<Item = (usize, &str, &str)> {
    profile["assistCharList"].as_array().into_iter().flatten().enumerate()
        .filter_map(|(idx, slot)| {
            let base = slot["charId"].as_str()?;
            let form = slot["currentTmpl"].as_str().filter(|id| !id.is_empty()).unwrap_or(base);
            Some((idx, base, form))
        })
}

impl QuestAssistPlan {
    pub fn local_offers(&self, catalog: &LocalQuestAssistCatalog, profession: &str) -> Vec<Value> {
        let Some(offers) = catalog.professions.get(profession) else { return Vec::new() };
        let available: Vec<_> = offers.iter().filter(|offer|
            assist_slots(offer).next().is_some_and(|(_, base, _)| !self.excluded.contains(base))
        ).collect();
        if available.is_empty() { return Vec::new() }
        available.iter().copied().cycle().skip(self.rotation % available.len())
            .take(available.len().min(catalog.display_limit)).cloned().collect()
    }

    pub fn finish(
        self, state: &mut PlayerState, pkg: Option<&Package>, now: i64,
        profession: &str, profiles: Vec<Value>, local: Vec<Value>,
    ) -> RuleResult<Option<(i64, Vec<Value>, Vec<Value>)>> {
        use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
        if self != quest_assist_plan(state, pkg, now, self.ask, self.squad.as_deref())? {
            return Ok(None);
        }
        let mut normal = Vec::new();
        let mut stars = Vec::new();
        if !profiles.is_empty() {
            let pkg = pkg.or_internal("助战内容包未加载")?;
            let limit = pkg.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
                .and_then(|root| root.i64("MaxSquadAssistDisplayNum"))
                .and_then(|v| usize::try_from(v).ok()).or_internal("缺少有效助战展示上限")?;
            let mut used = BTreeSet::new();
            let mut profession_cache = BTreeMap::new();
            for mut profile in profiles {
                let list = if profile["isStarFriend"].as_bool() == Some(true) { &mut stars } else { &mut normal };
                if list.len() >= limit { continue; }
                let chosen = assist_slots(&profile).find(|(_, base, form)| {
                    if self.excluded.contains(*base) || used.contains(*base) { return false; }
                    *profession_cache.entry((*form).to_owned()).or_insert_with(||
                        crate::char_profession(pkg, form).as_deref() == Some(profession))
                }).map(|(index, base, _)| (index, base.to_owned()));
                if let Some((slot, base)) = chosen {
                    used.insert(base);
                    profile["assistSlotIndex"] = json!(slot);
                    list.push(profile);
                }
            }
        }
        if normal.is_empty() && stars.is_empty() { normal = local; }
        // An empty view is not a successful refresh; don't start a cooldown or skip a page.
        let shown = !normal.is_empty() || !stars.is_empty();
        if shown && self.after != self.before {
            crate::ext::ext_write(state, &["socialAssist", "quest"], &self.after)?;
        }
        let allow = if shown { self.after.allow_ask } else { self.before.allow_ask };
        Ok(Some((allow.max(now), normal, stars)))
    }
}

pub fn ticket_assist_page(state: &mut PlayerState, profession: &str) -> RuleResult<u64> {
    Ok(crate::ext::ext_read(state, &["socialAssist", "ticketPages", profession])?.unwrap_or(0))
}

/// Both the offered recruit options and the cursor belong to the same staged player transaction.
pub fn finish_ticket_assist_page(
    state: &mut PlayerState, profession: &str, page: u64,
    populate: impl FnOnce(&mut PlayerState) -> RuleResult<bool>,
) -> RuleResult<bool> {
    if ticket_assist_page(state, profession)? != page { return Ok(false); }
    if populate(state)? {
        crate::ext::ext_write(state, &["socialAssist", "ticketPages", profession], &page.wrapping_add(1))?;
    }
    Ok(true)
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
        let limit = rules.daily_add_uids.ok_or(SocialReject::MissingRule)?;
        if self.today_added_uids(from, now) >= limit && last < daily_start(now) {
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
