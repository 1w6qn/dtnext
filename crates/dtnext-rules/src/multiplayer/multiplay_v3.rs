mod battle;
mod collection;
mod content;
mod invitation;
pub(crate) mod missions;
mod progression;
mod season;

use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use self::content::Season;
use super::{multiplay_battle::string, multiplay_squad};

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

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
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
) -> RuleResult<Vec<String>> {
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
) -> RuleResult<Option<Vec<GrantedItem>>> {
    let id = some_or!(reward.id.strip_suffix("_token_cap").filter(|id| is_activity(package, id)), return Ok(None));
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
) -> RuleResult<Value> {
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
    RuleError::reject_if(now < season.start || now > until, "促融共竞当前时段不开放该操作")?;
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
) -> RuleResult {
    let id = string(like, "activityId")?;
    let season = content::load(package, id)?;
    RuleError::reject_if(
        string(like, "partnerUid")? != uid || string(like, "sourceUid")? == uid
            || !(season.start..=season.reward_end).contains(&sent_at),
        "无效的促融共竞点赞记录",
    )?;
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

fn list<'a>(args: &'a Value, name: &str) -> RuleResult<&'a [Value]> {
    args.get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| RuleError::bad_request(format!("缺少或无效的促融共竞列表 {name}")))
}

fn number(value: &Value, name: &str) -> i64 {
    value.get(name).and_then(Value::as_i64).unwrap_or_default()
}

fn stage_value(state: &mut PlayerState, id: &str, stage: &str, field: &str) -> i64 {
    state.get_i64_or_zero(&["activity", FAMILY, id, "stage", stage, field])
}

fn mode_stars(state: &mut PlayerState, season: &Season, mode: &str) -> i64 {
    season.data["MapTypeDataDict"][mode]["StageIdInModeList"].array_items()
        .filter_map(Value::as_str)
        .map(|stage| stage_value(state, &season.id, stage, "star").clamp(0, 3))
        .sum()
}

fn mode_unlocked(state: &mut PlayerState, season: &Season, mode: &str, now: i64) -> bool {
    let data = &season.data["MapTypeDataDict"][mode];
    if !season.mode_open(mode, now) {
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
    cond.is_object() && season.data["MapDataDict"].object_entries()
        .filter(|(stage, row)| {
            row["ModeId"].as_str().is_some_and(|mode| {
                season.data["MapTypeDataDict"][mode]["Difficulty"] == cond["Diff"]
            })
                && stage_value(state, &season.id, stage, "star") >= number(cond, "RequireMapStar")
        })
        .count() as i64 >= number(cond, "CompleteMapCount")
}

fn reverse_open(state: &mut PlayerState, season: &Season) -> bool {
    let cond = &season.data["ConstData"]["InverseUnlockCond"];
    cond.is_object() && season.data["MapTypeDataDict"].object_entries()
        .filter(|(_, mode)| mode["Difficulty"] == cond["Diff"])
        .map(|(id, _)| mode_stars(state, season, id))
        .sum::<i64>() >= number(cond, "RequireStarCnt")
}

impl Season {
    fn buff_path(&self, field: &'static str) -> [&str; 6] {
        ["activity", FAMILY, &self.id, "troop", "buff", field]
    }

    fn collection_path(&self, group: &'static str, field: &'static str) -> [&str; 6] {
        ["activity", FAMILY, &self.id, "collection", group, field]
    }
}

fn buff_coin(state: &mut PlayerState, season: &Season) -> i64 {
    state.get_i64_or_zero(&season.buff_path("coin"))
}

fn unlock_status(state: &mut PlayerState, season: &Season, now: i64) -> Value {
    let modes: Vec<_> = season.data["MapTypeDataDict"].object_entries()
        .filter(|(id, row)| row["Difficulty"] != "TRAINING" && mode_unlocked(state, season, id, now))
        .map(|(id, _)| id)
        .collect();
    json!({"mentor":mentor_open(state, season),"reverse":reverse_open(state, season),"modeList":modes})
}

fn notify_unlocks(
    state: &mut PlayerState, season: &Season, now: i64, before: Option<Value>, coin: i64,
) -> RuleResult {
    let path = [EXT, &season.id, "observedUnlocks"];
    let current = unlock_status(state, season, now);
    let cached = crate::ext::ext_get(state, &path);
    let active = (season.start..=season.end).contains(&now);
    let earned_key = buff_coin(state, season) > coin;
    if active {
        if let Some(old) = cached.as_ref().or(before.as_ref()) {
            let modes: Vec<_> = current["modeList"].array_items()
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
) -> RuleResult<Value> {
    let id = season.id.as_str();
    let global_ban = state
        .get(&["activity", FAMILY, id, "globalBan"])
        .and_then(|value| value.as_bool());
    let banned_until = state.get_i64_or_zero(&["activity", FAMILY, id, "match", "bannedUntilTs"]);
    if global_ban == Some(true) || banned_until > now {
        return Ok(json!({"result":2,"team":null}));
    }
    let constants = &season.data["ConstData"];
    let required_stars = number(constants, "TeamUnlockParam");
    if required_stars > 0 {
        let stage = constants["TeamUnlockStageId"].as_str().or_internal("促融共竞缺少入门训练关卡")?;
        RuleError::reject_if(stage_value(state, id, stage, "star") < required_stars, "请先完成促融共竞入门训练")?;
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
            let mode_type = mode["Mode"].as_str()
                .ok_or_else(|| RuleError::internal(format!("促融共竞项目 {mode_id} 缺少模式类型")))?;
            let difficulty = mode["Difficulty"].as_str()
                .ok_or_else(|| RuleError::internal(format!("促融共竞项目 {mode_id} 缺少难度")))?;
            if difficulty == "TRAINING"
                || !mode_unlocked(state, season, mode_id, now)
                || !roster_eligible(&squads[mode_type], &characters, required_chars)
            {
                continue;
            }
            let available: Vec<_> = mode["StageIdInModeList"].array_items()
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
                mode_difficulty.insert(mode_id.as_str(), difficulty);
                stages.insert(mode_id.as_str(), available);
            }
        }
    }
    RuleError::reject_if(stages.is_empty(), "请为可参赛项目配置足够的干员")?;
    let reverse_unlocked = reverse_open(state, season);
    let mut response = json!({"result": 0});
    if action == Action::StartMatch {
        let option = &args["option"];
        let selected = list(option, "modeList")?;
        let modes: BTreeSet<_> = selected.iter().filter_map(Value::as_str).collect();
        RuleError::reject_if(
            modes.is_empty()
                || modes.len() != selected.len()
                || modes.iter().any(|mode| !stages.contains_key(mode)),
            "匹配项目不可用",
        )?;
        let mentor = number(option, "mentorType");
        let reverse = number(option, "reverse");
        RuleError::reject_if(!(0..=2).contains(&mentor) || !(0..=1).contains(&reverse), "无效的匹配身份或互选设置")?;
        RuleError::reject_if(mentor == 1 && !mentor_open(state, season), "教练身份尚未解锁")?;
        RuleError::reject_if(reverse == 1 && !reverse_unlocked && !(id == "act2multi" && mentor == 2), "互选模式尚未解锁")?;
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
    profile["title"] = state
        .get(&["activity", FAMILY, id, "collection", "title", "select"])
        .unwrap_or(json!([]));
    profile["squads"] = squads;
    profile["buffs"] = state
        .get(&["activity", FAMILY, id, "troop", "buff"])
        .unwrap_or(json!({}));
    profile["characters"] = characters;
    profile["modeSquads"] = json!(mode_squads);
    profile["modeDifficulty"] = json!(mode_difficulty);
    profile["stageSelection"] = json!(stage_selection);
    profile["stageReverseUnlocked"] = json!(reverse_unlocked);
    let temporary_max = season.data["IdentityDataList"].array_items()
        .find(|identity| identity["Type"] == "TEMPORARY")
        .map_or(0, |identity| number(identity, "MaxNum"));
    profile["tempCharMax"] = json!(temporary_max);
    profile["tempChars"] = temporary_operators(package, season);
    profile["nameCard"] = state.get(&["nameCardStyle"]).unwrap_or(json!({}));
    response["profile"] = profile;
    response["stages"] = json!(stages);
    Ok(response)
}

fn temporary_operators(package: &Package, season: &Season) -> Value {
    let candidates: BTreeMap<_, _> = season.data["TempCharDataList"].array_items().enumerate()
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
    if let Some(count) = multiplay_squad::selected_count(squad, characters) {
        return count >= required;
    }
    let owned: BTreeSet<_> =
        characters.object_values()
            .filter_map(|character| character["charId"].as_str())
            .collect();
    owned.len() >= required
}
