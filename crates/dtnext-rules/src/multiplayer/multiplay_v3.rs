mod battle;
pub(crate) mod collection;
mod content;
mod invitation;
pub(crate) mod missions;
mod progression;
mod season;

use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use self::content::Season;
use crate::{GrantedItem, RuleError};

pub(crate) const FAMILY: &str = content::ACTIVITY_TYPE;
const EXT: &str = "multiplayV3";
pub const LIKE_EVENT: &str = "multiplayV3Like";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    GetInfo,
    SetSquads,
    SetBuff,
    UnlockBuff,
    ChangeTitle,
    ChangePhoto,
    CommitAlbum,
    CreateTeam,
    JoinTeam,
    StartMatch,
    QueryMatch,
    BattleStart,
    BattleFinish,
    RecordOutcome,
    GuideBattleStart,
    GuideBattleFinish,
    Report,
    SettleLike,
    InviteRefresh,
    InviteReceive,
    InviteProcess,
    InviteSwitch,
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    season::refresh(state, package, now)?;
    if season::check_entry(state).is_ok() {
        for id in content::rewarding_seasons(package, now) {
            missions::refresh(state, package, now, id)?;
        }
    }
    Ok(())
}

pub fn is_activity(package: &Package, id: &str) -> bool {
    package
        .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)
        .and_then(|row| package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, row.i64("Type")?))
        == Some(FAMILY)
}

pub fn activity_ids(package: &Package) -> Vec<String> {
    let mut ids = package
        .keys(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO)
        .unwrap_or_default();
    ids.retain(|id| is_activity(package, id));
    ids
}

pub(crate) fn settle_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    group: Option<&str>,
) -> Result<Vec<String>, RuleError> {
    let group = group.or_else(|| {
        pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id)?
            .str("MedalGroupId")
    });
    crate::medal_progress::settle_medal_group(state, pkg, now, group)
}

pub(crate) fn grant_points(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: &RewardBundle,
) -> Result<Option<Vec<GrantedItem>>, RuleError> {
    let Some(id) = reward
        .id
        .strip_suffix("_token_cap")
        .filter(|id| is_activity(package, id))
    else {
        return Ok(None);
    };
    let season = content::load(package, id)?;
    if !(season.start..=season.reward_end).contains(&now) {
        return Ok(Some(Vec::new()));
    }
    season::ensure(state, &season)?;
    let (added, mut items) = progression::add_points(state, package, &season, now, reward.count)?;
    if added > 0 {
        items.insert(
            0,
            GrantedItem {
                id: reward.id.clone(),
                count: added,
                ty: reward.item_type.clone(),
            },
        );
    }
    Ok(Some(items))
}

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    now: i64,
    action: Action,
    args: &Value,
) -> Result<Value, RuleError> {
    let activity_id = string(args, "activityId")?;
    let season = content::load(package, activity_id)?;
    let until = match action {
        Action::CreateTeam
        | Action::JoinTeam
        | Action::StartMatch
        | Action::QueryMatch
        | Action::BattleStart
        | Action::GuideBattleStart
        | Action::InviteReceive => season.end,
        _ => season.reward_end,
    };
    if now < season.start || now > until {
        return Err(RuleError::bad_request("促融共竞当前时段不开放该操作"));
    }
    season::check_entry(state)?;
    season::ensure(state, &season)?;
    season::refresh_daily(state, &season, now)?;
    let before = unlock_status(state, &season, now);
    let coin = buff_coin(state, &season);
    let notices = crate::system_push::RequestNotices::capture(state);
    let mut result = match action {
        Action::GetInfo => {
            missions::refresh(state, package, now, activity_id)?;
            Ok(json!({}))
        }
        Action::QueryMatch => Ok(json!({"result": 0})),
        Action::SetSquads => collection::set_squads(state, package, &season, args),
        Action::SetBuff => collection::set_buff(state, &season, args),
        Action::UnlockBuff => collection::unlock_buff(state, &season, args),
        Action::ChangeTitle => collection::change_title(state, &season, args),
        Action::ChangePhoto => collection::change_photo(state, &season, now, args),
        Action::CommitAlbum => collection::commit_album(state, package, &season, now, args),
        Action::CreateTeam | Action::JoinTeam | Action::StartMatch => {
            admission(state, package, uid, &season, now, action, args)
        }
        Action::BattleStart => battle::start(state, uid, &season, now, args, false),
        Action::GuideBattleStart => battle::start(state, uid, &season, now, args, true),
        Action::BattleFinish | Action::RecordOutcome => {
            let (mut response, new_scene) = battle::finish_multi(state, package, uid, &season, now, args, action)?;
            if let Some(scene) = new_scene {
                notify_unlocks(state, &season, now, Some(before), coin)?;
                notices.finish_scene(
                    state, activity_id, scene, action == Action::RecordOutcome, &mut response,
                )?;
            }
            return Ok(response);
        }
        Action::GuideBattleFinish => battle::finish_guide(state, package, &season, now, args),
        Action::Report => collection::report(state, &season, now, args),
        Action::SettleLike => collection::send_like(state, uid, &season, now, args),
        Action::InviteRefresh
        | Action::InviteReceive
        | Action::InviteProcess
        | Action::InviteSwitch => invitation::execute(state, &season, now, action, args),
    }?;
    // 接收邀请的响应返回给邀请方，受邀玩家的提示留给本人同步。
    let direct = action != Action::InviteReceive
        && result["result"].as_i64().is_none_or(|code| code == 0);
    notify_unlocks(state, &season, now, Some(before), coin)?;
    if direct {
        let messages = notices.take(state)?;
        if !messages.is_empty() {
            result["pushMessage"] = Value::Array(messages);
        }
    }
    Ok(result)
}

pub(crate) fn deliver_like(
    state: &mut PlayerState, package: &Package, uid: &str, now: i64, sent_at: i64, like: &Value,
) -> Result<(), RuleError> {
    let id = string(like, "activityId")?;
    let season = content::load(package, id)?;
    if string(like, "partnerUid")? != uid || string(like, "sourceUid")? == uid
        || !(season.start..=season.reward_end).contains(&sent_at)
    {
        return Err(RuleError::bad_request("无效的促融共竞点赞记录"));
    }
    season::check_entry(state)?;
    season::ensure(state, &season)?;
    if (season.start..=season.reward_end).contains(&now) {
        season::refresh_daily(state, &season, now)?;
    }
    let before = unlock_status(state, &season, now);
    let coin = buff_coin(state, &season);
    collection::receive_like(state, &season, like)?;
    missions::refresh(state, package, now, id)?;
    notify_unlocks(state, &season, now, Some(before), coin)
}

fn string<'a>(args: &'a Value, name: &str) -> Result<&'a str, RuleError> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("缺少或无效的促融共竞参数 {name}")))
}

fn list<'a>(args: &'a Value, name: &str) -> Result<&'a [Value], RuleError> {
    args.get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| RuleError::bad_request(format!("缺少或无效的促融共竞列表 {name}")))
}

fn number(value: &Value, name: &str) -> i64 {
    value.get(name).and_then(Value::as_i64).unwrap_or_default()
}

fn stage_value(state: &mut PlayerState, id: &str, stage: &str, field: &str) -> i64 {
    state
        .get_i64(&["activity", FAMILY, id, "stage", stage, field])
        .unwrap_or(0)
}

fn mode_stars(state: &mut PlayerState, season: &Season, mode: &str) -> i64 {
    season.data["MapTypeDataDict"][mode]["StageIdInModeList"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|stage| stage_value(state, &season.id, stage, "star").clamp(0, 3))
        .sum()
}

fn mode_unlocked(state: &mut PlayerState, season: &Season, mode: &str, now: i64) -> bool {
    let data = &season.data["MapTypeDataDict"][mode];
    if !data.is_object() || !season.mode_open(mode, now) {
        return false;
    }
    let required = number(data, "MatchUnlockParam");
    required <= 0
        || data["MatchUnlockModeId"]
            .as_str()
            .is_some_and(|previous| mode_stars(state, season, previous) >= required)
}

fn mentor_open(state: &mut PlayerState, season: &Season) -> bool {
    let cond = &season.data["MatchPosDataDict"]["COACH"]["UnlockCond"];
    cond.is_object() && season.data["MapDataDict"]
        .as_object().into_iter().flatten()
        .filter(|(stage, row)| {
            let mode = row["ModeId"].as_str().unwrap_or_default();
            season.data["MapTypeDataDict"][mode]["Difficulty"] == cond["Diff"]
                && stage_value(state, &season.id, stage, "star") >= number(cond, "RequireMapStar")
        })
        .count() as i64 >= number(cond, "CompleteMapCount")
}

fn reverse_open(state: &mut PlayerState, season: &Season) -> bool {
    let cond = &season.data["ConstData"]["InverseUnlockCond"];
    cond.is_object() && season.data["MapTypeDataDict"]
        .as_object().into_iter().flatten()
        .filter(|(_, mode)| mode["Difficulty"] == cond["Diff"])
        .map(|(id, _)| mode_stars(state, season, id))
        .sum::<i64>() >= number(cond, "RequireStarCnt")
}

fn buff_coin(state: &mut PlayerState, season: &Season) -> i64 {
    state.get_i64(&["activity", FAMILY, &season.id, "troop", "buff", "coin"])
        .unwrap_or(0)
}

fn unlock_status(state: &mut PlayerState, season: &Season, now: i64) -> Value {
    let modes: Vec<_> = season.data["MapTypeDataDict"].as_object().into_iter().flatten()
        .filter(|(id, row)| row["Difficulty"] != "TRAINING" && mode_unlocked(state, season, id, now))
        .map(|(id, _)| id)
        .collect();
    json!({"mentor":mentor_open(state, season),"reverse":reverse_open(state, season),"modeList":modes})
}

fn notify_unlocks(
    state: &mut PlayerState, season: &Season, now: i64, before: Option<Value>, coin: i64,
) -> Result<(), RuleError> {
    let path = [EXT, &season.id, "observedUnlocks"];
    let current = unlock_status(state, season, now);
    let cached = crate::ext::ext_get(state, &path);
    let active = (season.start..=season.end).contains(&now);
    let earned_key = buff_coin(state, season) > coin;
    if active {
        if let Some(old) = cached.as_ref().or(before.as_ref()) {
            let modes: Vec<_> = current["modeList"].as_array().into_iter().flatten()
                .filter(|id| !old["modeList"].as_array().is_some_and(|values| values.contains(id)))
                .collect();
            let mentor = current["mentor"] == true && old["mentor"] != true;
            let reverse = current["reverse"] == true && old["reverse"] != true;
            if mentor || reverse || earned_key || !modes.is_empty() {
                crate::system_push::enqueue(state, "multiplayerV3NewUnlock",
                    json!({"activityId":season.id,"mentor":mentor,"reverse":reverse,
                        "buffCoin":earned_key,"modeList":modes}))?;
            }
        }
        if cached.as_ref() != Some(&current) {
            crate::ext::ext_set(state, &path, current)?;
        }
    } else if earned_key {
        // 活动结束前开局的对战可以在领奖期结算，此时只提示实际发放的钥匙。
        crate::system_push::enqueue(state, "multiplayerV3NewUnlock",
            json!({"activityId":season.id,"mentor":false,"reverse":false,
                "buffCoin":true,"modeList":[]}))?;
    }
    Ok(())
}

fn admission(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    season: &Season,
    now: i64,
    action: Action,
    args: &Value,
) -> Result<Value, RuleError> {
    let id = season.id.as_str();
    let global_ban = state
        .get(&["activity", FAMILY, id, "globalBan"])
        .and_then(|value| value.as_bool());
    let banned_until = state
        .get_i64(&["activity", FAMILY, id, "match", "bannedUntilTs"])
        .unwrap_or(0);
    if global_ban == Some(true) || banned_until > now {
        return Ok(json!({"result":2,"team":null}));
    }
    let constants = &season.data["ConstData"];
    if let Some(stage) = constants["TeamUnlockStageId"]
        .as_str()
        .filter(|stage| !stage.is_empty())
    {
        if stage_value(state, id, stage, "star") < number(constants, "TeamUnlockParam") {
            return Err(RuleError::bad_request("请先完成促融共竞入门训练"));
        }
    }
    let mut stages = BTreeMap::new();
    let mut mode_squads = BTreeMap::new();
    let mut mode_difficulty = BTreeMap::new();
    let mut stage_selection = BTreeMap::new();
    let characters = state.get(&["troop", "chars"]).unwrap_or(json!({}));
    let squads = state
        .get(&["activity", FAMILY, id, "troop", "squads"])
        .unwrap_or(json!({}));
    let required_chars = number(constants, "MaxUnlockNum").max(0) as usize;
    if let Some(modes) = season.data["MapTypeDataDict"].as_object() {
        for (mode_id, mode) in modes {
            let mode_type = mode["Mode"].as_str().unwrap_or_default();
            if mode["Difficulty"] == "TRAINING"
                || !mode_unlocked(state, season, mode_id, now)
                || !roster_eligible(&squads[mode_type], &characters, required_chars)
            {
                continue;
            }
            let available: Vec<_> = mode["StageIdInModeList"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|stage| season.stage_open(stage, now))
                .collect();
            if !available.is_empty() {
                let unlock_all = mode_type == "NORMAL"
                    && mode_stars(state, season, mode_id) >= number(constants, "DifUnlockCond");
                let selectable: Vec<_> = available
                    .iter()
                    .copied()
                    .filter(|stage| {
                        unlock_all
                            || match mode_type {
                                "RAFT" => stage_value(state, id, stage, "exScore") >= 4000,
                                "DEFENCE" => {
                                    crate::ext::ext_get_i64(state, &[EXT, id, "waveRecord", stage])
                                        .is_some_and(|wave| {
                                            wave >= number(constants, "DefenseOrdMax")
                                        })
                                }
                                _ => stage_value(state, id, stage, "star") >= 3,
                            }
                    })
                    .collect();
                stage_selection.insert(mode_id.as_str(), selectable);
                mode_squads.insert(mode_id.as_str(), mode_type);
                mode_difficulty.insert(
                    mode_id.as_str(),
                    mode["Difficulty"].as_str().unwrap_or_default(),
                );
                stages.insert(mode_id.as_str(), available);
            }
        }
    }
    if stages.is_empty() {
        return Err(RuleError::bad_request("请为可参赛项目配置足够的干员"));
    }
    let reverse_unlocked = reverse_open(state, season);
    let mut response = json!({"result": 0});
    if action == Action::StartMatch {
        let option = &args["option"];
        let selected = list(option, "modeList")?;
        let modes: BTreeSet<_> = selected.iter().filter_map(Value::as_str).collect();
        if modes.is_empty()
            || modes.len() != selected.len()
            || modes.iter().any(|mode| !stages.contains_key(mode))
        {
            return Err(RuleError::bad_request("匹配项目不可用"));
        }
        let mentor = number(option, "mentorType");
        let reverse = number(option, "reverse");
        if !(0..=2).contains(&mentor) || !(0..=1).contains(&reverse) {
            return Err(RuleError::bad_request("无效的匹配身份或互选设置"));
        }
        if mentor == 1 && !mentor_open(state, season) {
            return Err(RuleError::bad_request("教练身份尚未解锁"));
        }
        if reverse == 1 && !reverse_unlocked && !(id == "act2multi" && mentor == 2) {
            return Err(RuleError::bad_request("互选模式尚未解锁"));
        }
        state.set_value(
            &["activity", FAMILY, id, "match", "lastModeList"],
            json!(selected),
        )?;
        state.set_i64(&["activity", FAMILY, id, "match", "lastMentorType"], mentor)?;
        state.set_i64(&["activity", FAMILY, id, "match", "lastReverse"], reverse)?;
        stages.retain(|mode, _| modes.contains(*mode));
        response["matchOptions"] = json!({"mentor": mentor, "reverse": reverse == 1});
    }
    let mut profile = crate::social_profile(state, uid);
    if let Some(profile) = profile.as_object_mut() {
        profile.insert(
            "title".into(),
            state
                .get(&["activity", FAMILY, id, "collection", "title", "select"])
                .unwrap_or(json!([])),
        );
        profile.insert("squads".into(), squads);
        profile.insert(
            "buffs".into(),
            state
                .get(&["activity", FAMILY, id, "troop", "buff"])
                .unwrap_or(json!({})),
        );
        profile.insert("characters".into(), characters);
        profile.insert("modeSquads".into(), json!(mode_squads));
        profile.insert("modeDifficulty".into(), json!(mode_difficulty));
        profile.insert("stageSelection".into(), json!(stage_selection));
        profile.insert("stageReverseUnlocked".into(), json!(reverse_unlocked));
        let temporary_max = season.data["IdentityDataList"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|identity| identity["Type"] == "TEMPORARY")
            .map_or(0, |identity| number(identity, "MaxNum"));
        profile.insert("tempCharMax".into(), json!(temporary_max));
        profile.insert("tempChars".into(), temporary_operators(package, season));
        profile.insert(
            "nameCard".into(),
            state.get(&["nameCardStyle"]).unwrap_or(json!({})),
        );
    }
    response["profile"] = profile;
    response["stages"] = json!(stages);
    Ok(response)
}

fn temporary_operators(package: &Package, season: &Season) -> Value {
    let candidates: BTreeMap<_, _> = season.data["TempCharDataList"].as_array().into_iter().flatten().enumerate()
        .filter_map(|(index, config)| {
            let id = config["CharId"].as_str()?;
            let character = package.record(CHARACTER_TABLE, CHARS_CONTAINER, id)?;
            let skills = character.list("Skills").map_or(0, |skills| skills.len());
            let phase = config["EvolvePhase"].as_i64().or_else(|| config["EvolvePhase"].as_str()?.strip_prefix("PHASE_")?.parse().ok())?;
            let skills = vec![json!({"unlock":1,"specializeLevel":number(config,"SpecializeLevel")}); skills];
            let inst = 1_000_000 + index;
            Some((inst.to_string(), json!({"instId":inst,"charId":id,"level":config["Level"],"evolvePhase":phase,
                "mainSkillLvl":config["MainSkillLevel"],"potentialRank":config["PotentialRank"],"favorPoint":config["FavorPoint"],
                "defaultSkillIndex":if skills.is_empty() {-1} else {0},"skills":skills,"skin":config["SkinId"]})))
        }).collect();
    json!(candidates)
}

fn roster_eligible(squad: &Value, characters: &Value, required: usize) -> bool {
    let slots: Vec<_> = ["prefer", "backup"]
        .into_iter()
        .flat_map(|side| squad[side].as_array().into_iter().flatten())
        .collect();
    let available: BTreeSet<_> = if slots.is_empty() {
        characters
            .as_object()
            .into_iter()
            .flat_map(|chars| chars.values())
            .filter_map(|character| character["charId"].as_str())
            .collect()
    } else {
        slots
            .iter()
            .filter_map(|slot| slot["charInstId"].as_i64())
            .filter_map(|instance| characters[instance.to_string()]["charId"].as_str())
            .collect()
    };
    available.len() >= required
}
