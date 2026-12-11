//! 水月与深蓝之树的追忆映射与深入探索。

use super::super::*;
use crate::grant::{RewardBundle, grant_rewards_with_chars};

const THEME: &str = "rogue_2";
const MONTH_TEAM: &str = "MONTH_TEAM";
const CHALLENGE: &str = "CHALLENGE";

fn topic_stored(pkg: &Package, now: i64) -> bool {
    pkg.record(RLV2_TABLE, "Topics", THEME)
        .and_then(|topic| topic.i64("FullStoredTime"))
        .is_some_and(|end| end > 0 && now >= end)
}

fn active_month(row: &Record<'_>, now: i64) -> bool {
    let start = row.i64("StartTime").unwrap_or_default();
    let end = row.i64("EndTime").unwrap_or_default();
    (start..end).contains(&now)
}

fn available_month(pkg: &Package, row: &Record<'_>, now: i64) -> bool {
    topic_stored(pkg, now) || active_month(row, now)
}

fn challenges<'a>(detail: &Record<'a>) -> impl Iterator<Item = Record<'a>> {
    detail
        .list("Challenges")
        .into_iter()
        .flat_map(|rows| (0..rows.len()).filter_map(move |i| rows.table(i)?.table("Value")))
}

fn completed(outer: &Value, id: &str) -> bool {
    outer["challenge"]["grade"][id].as_i64() == Some(2)
        || outer["challenge"]["reward"][id].as_i64() == Some(1)
}

pub(crate) fn sync_outer(pkg: &Package, outer: &mut Value, now: i64) {
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return;
    };
    let normal_ending = outer
        .pointer("/record/endingCnt/NORMAL")
        .and_then(Value::as_object)
        .is_some_and(|counts| counts.values().any(|count| count.as_i64().unwrap_or(0) > 0));
    let normal_run = normal_ending
        || outer
            .pointer("/record/modeCnt/NORMAL")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            > 0
        || outer
            .pointer("/collect/mode/MONTH_TEAM/state")
            .and_then(Value::as_i64)
            == Some(1);
    let challenge_open = normal_ending
        && detail.list("Difficulties").is_some_and(|rows| {
            (0..rows.len()).filter_map(|i| rows.table(i)).any(|row| {
                row.i64("ModeDifficulty") == Some(mode_id(CHALLENGE))
                    && row
                        .str("EnrollId")
                        .filter(|id| !id.is_empty())
                        .is_none_or(|id| {
                            scrap::row(&detail, "Enrolls", id)
                                .and_then(|enroll| enroll.i64("EnrollTime"))
                                .is_some_and(|start| now >= start)
                        })
            })
        });
    for (mode, open) in [(MONTH_TEAM, normal_run), (CHALLENGE, challenge_open)] {
        let entry = &mut outer["collect"]["mode"][mode];
        if open || entry.is_null() {
            *entry = json!({"state":i64::from(open),"progress":[0,1]});
        }
    }
    if normal_run {
        let valid: Vec<_> = detail
            .list("MonthSquad")
            .into_iter()
            .flat_map(|rows| {
                (0..rows.len()).filter_map(move |i| {
                    let entry = rows.table(i)?;
                    available_month(pkg, &entry.table("Value")?, now)
                        .then(|| entry.str("Key"))
                        .flatten()
                })
            })
            .collect();
        if !outer["monthTeam"].is_object() {
            outer["monthTeam"] = json!({"reward":{},"mission":{}});
        }
        outer["monthTeam"]["valid"] = json!(valid);
    }
    if challenge_open {
        if !outer["challenge"].is_object() {
            outer["challenge"] = json!({"reward":{},"grade":{},"collect":{},"highScore":{}});
        }
        let mut rows: Vec<_> = challenges(&detail).collect();
        rows.sort_by_key(|row| (row.i64("ChallengeGroup"), row.i64("SortId")));
        let mut previous_group = None;
        let mut previous_complete = false;
        for row in rows {
            let Some(id) = row.str("ChallengeId") else {
                continue;
            };
            let group = row.i64("ChallengeGroup");
            let done = completed(outer, id);
            let open = group != previous_group || previous_complete;
            let existing = outer["challenge"]["grade"][id].as_i64().unwrap_or(0);
            outer["challenge"]["grade"][id] = json!(if done {
                2
            } else {
                existing.max(i64::from(open))
            });
            previous_group = group;
            previous_complete = done;
        }
    }
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    mode: &str,
    id: Option<&str>,
    grade: i64,
    now: i64,
) -> Result<Option<Value>, RuleError> {
    if current_theme(state).is_some() {
        return Err(RuleError::bad_request("请先结算当前集成战略对局"));
    }
    let cooldown_field = match mode {
        "NORMAL" => Some("OrdiModeReOpenCoolDown"),
        MONTH_TEAM => Some("MonthModeReOpenCoolDown"),
        _ => None,
    };
    if let Some(cooldown) = cooldown_field
        .and_then(|field| {
            pkg.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")?
                .table("Constant")?
                .i64(field)
        })
        .filter(|&seconds| seconds > 0)
    {
        let last = state
            .get_i64(&["rlv2", "outer", THEME, "record", "last"])
            .unwrap_or_default();
        if last > 0 && now < last.saturating_add(cooldown) {
            return Err(RuleError::bad_request("水月与深蓝之树仍在重返陆地冷却中"));
        }
    }
    let mut outer = state
        .get(&["rlv2", "outer", THEME])
        .unwrap_or_else(|| json!({}));
    sync_outer(pkg, &mut outer, now);
    let id = id.unwrap_or_default();
    let character = match mode {
        MONTH_TEAM if grade == 0 => {
            let allowed = outer["monthTeam"]["valid"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|v| v.as_str() == Some(id)));
            let row = scrap::row(detail, "MonthSquad", id)
                .filter(|_| {
                    allowed && outer["collect"]["mode"][MONTH_TEAM]["state"].as_i64() == Some(1)
                })
                .ok_or_else(|| RuleError::bad_request("该追忆映射尚未开放"))?;
            let char_id = row
                .list("TeamChars")
                .and_then(|chars| chars.table(0))
                .and_then(|char| char.str("TeamCharId"))
                .ok_or_else(|| RuleError::internal("追忆映射干员内容缺失"))?;
            Some(super::super::blackstream_opening::monthly_character(pkg, char_id)?)
        }
        CHALLENGE if grade == 0 => {
            if outer["collect"]["mode"][CHALLENGE]["state"].as_i64() != Some(1)
                || outer["challenge"]["grade"][id].as_i64().unwrap_or(0) < 1
            {
                return Err(RuleError::bad_request("该深入探索条目尚未开放"));
            }
            None
        }
        MONTH_TEAM | CHALLENGE => return Err(RuleError::bad_request("集成战略模式不支持该难度")),
        _ => None,
    };
    state.set_value(&["rlv2", "outer", THEME], outer)?;
    Ok(character)
}

pub(in crate::rlv2) fn investigation(current: &Value) -> Option<i64> {
    let game = current.get("game")?;
    if game["theme"].as_str() != Some(THEME) || game["mode"].as_str() != Some(CHALLENGE) {
        return None;
    }
    game["predefined"]
        .as_str()?
        .strip_prefix("rogue_2_challenge_")?
        .parse()
        .ok()
}

// 内容包未结构化各期固定收藏品。按 PRTS 的收藏品编号和 ArchiveComp.Relic.OrderId 对应。
pub(in crate::rlv2) fn opening_relics(mode: &str, id: &str) -> &'static [&'static str] {
    match (mode, id) {
        (MONTH_TEAM, "month_team_1") => &["rogue_2_relic_fight_127"],
        (MONTH_TEAM, "month_team_2") => &["rogue_2_relic_fight_107"],
        (MONTH_TEAM, "month_team_3") => &["rogue_2_relic_fight_130"],
        (MONTH_TEAM, "month_team_4") => &["rogue_2_relic_fight_30"],
        (MONTH_TEAM, "month_team_5") => &["rogue_2_relic_fight_85"],
        (MONTH_TEAM, "month_team_6") => &["rogue_2_relic_fight_80"],
        (MONTH_TEAM, "month_team_7") => &["rogue_2_relic_fight_54"],
        (MONTH_TEAM, "month_team_8") => &["rogue_2_relic_fight_132"],
        (CHALLENGE, "rogue_2_challenge_01") => &["rogue_2_relic_fight_124"],
        (CHALLENGE, "rogue_2_challenge_02") => {
            &["rogue_2_relic_grace_50", "rogue_2_relic_grace_51"]
        }
        (CHALLENGE, "rogue_2_challenge_03") => {
            &["rogue_2_relic_fight_113", "rogue_2_relic_fight_114"]
        }
        (CHALLENGE, "rogue_2_challenge_04") => &["rogue_2_relic_grace_59"],
        (CHALLENGE, "rogue_2_challenge_05") => &["rogue_2_relic_grace_61"],
        (CHALLENGE, "rogue_2_challenge_06") => &["rogue_2_relic_fight_12"],
        (CHALLENGE, "rogue_2_challenge_07") => {
            &["rogue_2_relic_fight_65", "rogue_2_relic_fight_67"]
        }
        (CHALLENGE, "rogue_2_challenge_08") => &[
            "rogue_2_relic_fight_122",
            "rogue_2_relic_fight_145",
            "rogue_2_relic_fight_146",
        ],
        (CHALLENGE, "rogue_2_challenge_09") => &[
            "rogue_2_relic_fight_133",
            "rogue_2_relic_fight_81",
            "rogue_2_relic_fight_84",
        ],
        (CHALLENGE, "rogue_2_challenge_10") => &[
            "rogue_2_relic_fight_29",
            "rogue_2_relic_fight_104",
            "rogue_2_relic_fight_130",
        ],
        (CHALLENGE, "rogue_2_challenge_11") => &[
            "rogue_2_relic_fight_85",
            "rogue_2_relic_fight_78",
            "rogue_2_relic_fight_80",
        ],
        (CHALLENGE, "rogue_2_challenge_12") => &[
            "rogue_2_relic_fight_83",
            "rogue_2_relic_fight_70",
            "rogue_2_relic_fight_69",
        ],
        _ => &[],
    }
}

pub(in crate::rlv2) fn opening_team(character: &Value, id: &str) -> Value {
    json!({"team":id,"chars":[{"charId":character["charId"],"tmplId":null,
        "uniEquipIdOfChar":character["currentEquip"],"type":"MONTHLY"}]})
}

pub(in crate::rlv2) fn finish_opening_event(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mut current: Value,
    mut player: Value,
) -> Result<Vec<Value>, RuleError> {
    let mut candidate = state.fork();
    let event = player["pending"]
        .as_array_mut()
        .filter(|pending| !pending.is_empty())
        .ok_or_else(|| RuleError::bad_request("没有待确认的开局步骤"))?
        .remove(0);
    let mut pushes = Vec::new();
    if event["type"].as_str() == Some("GAME_INIT_TEAM") {
        let path = ["rlv2", "run", "mappedCharacter"];
        let character = crate::ext::ext_get(&mut candidate, &path)
            .ok_or_else(|| RuleError::bad_request("没有待加入的映射对象"))?;
        current["troop"]["chars"]["1"] = character;
        crate::ext::ext_remove(&mut candidate, &path)?;
        candidate.set_value(&["rlv2", "current", "troop"], current["troop"].take())?;
    } else {
        let detail = pkg
            .record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .ok_or_else(|| RuleError::internal("水月与深蓝之树内容缺失"))?;
        for id in event["content"]["initModeRelic"]["items"]
            .as_array()
            .into_iter()
            .flatten()
        {
            pushes.extend(grant_reward_item(
                &mut candidate,
                pkg,
                THEME,
                &detail,
                &mut player,
                &mut current,
                &json!({"id":id,"count":1}),
                now,
            )?);
            if let Some(id) = id.as_str() {
                for buff in relic_buffs(pkg, THEME, id)
                    .into_iter()
                    .flatten()
                    .filter(|buff| buff.key == "immediate_reward")
                {
                    if let Some(id) = buff.text("id") {
                        let count = buff.num("count").unwrap_or(1.0) as i64;
                        pushes.extend(grant_reward_item(
                            &mut candidate,
                            pkg,
                            THEME,
                            &detail,
                            &mut player,
                            &mut current,
                            &json!({"id":id,"count":count}),
                            now,
                        )?);
                    }
                }
            }
        }
        candidate.set_value(
            &["rlv2", "current", "inventory"],
            current["inventory"].take(),
        )?;
        candidate.set_value(&["rlv2", "current", "module"], current["module"].take())?;
        candidate.set_value(&["rlv2", "current", "buff"], current["buff"].take())?;
    }
    candidate.set_value(&["rlv2", "current", "player"], player)?;
    *state = candidate;
    Ok(pushes)
}

pub(in crate::rlv2) fn opening_virtues(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    now: i64,
    pool: Option<&RunPoolConfig>,
) -> Result<Vec<Value>, RuleError> {
    match investigation(current) {
        Some(6) => current["buff"]["squadBuff"] = json!(["rogue_2_virtue_12"]),
        Some(7) => {
            current["buff"]["squadBuff"] = json!(["rogue_2_virtue_13"]);
            super::super::dice::grant_immediate_virtues(detail, current, now, "investigation-start", 1);
        }
        Some(8) => {
            super::super::dice::grant_immediate_virtues(detail, current, now, "investigation-start", 4)
        }
        _ => return Ok(Vec::new()),
    }
    let generosity = "rogue_2_virtue_14";
    if !current["buff"]["squadBuff"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|id| id.as_str() == Some(generosity)))
    {
        return Ok(Vec::new());
    }
    let mut pushes = Vec::new();
    let mut player = current["player"].take();
    for reward in virtue_relics(state, detail, current, generosity, now, "initial", pool) {
        // 官服 268/270：开局启示发出的 4 件计入进度，确认模式固定藏品时不再计数。
        progress(pkg, current, &mut player, "ITEM_GET", "RELIC", 1);
        pushes.extend(grant_reward_item(
            state,
            pkg,
            THEME,
            detail,
            &mut player,
            current,
            &reward,
            now,
        )?);
    }
    current["player"] = player;
    Ok(pushes)
}

pub(in crate::rlv2) fn virtue_relics(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    virtue: &str,
    now: i64,
    event: &str,
    config: Option<&RunPoolConfig>,
) -> Vec<Value> {
    let Some(buffs) = scrap::row(detail, "SquadBuffData", virtue).and_then(|row| row.list("Buffs"))
    else {
        return Vec::new();
    };
    let count = (0..buffs.len())
        .filter_map(|i| buffs.table(i))
        .filter(|buff| buff.str("Key") == Some("immediate_reward"))
        .count();
    if count == 0 {
        return Vec::new();
    }
    let mut relics = super::super::caerula_archive::pool(state, detail, current, "relic");
    relics.retain(|id| !id.contains("_final_") && !super::super::blackstream_mechanics::has_relic(current, id));
    pick_pool_n(
        seed(now, THEME, &format!("virtue-relics|{event}|{virtue}")),
        &relics,
        count,
        config,
        PoolKind::ItemRelic,
    )
    .into_iter()
    .map(|id| json!({"id":id,"count":1}))
    .collect()
}

pub(in crate::rlv2) fn monthly_tickets(
    theme: &str,
    group: &str,
    now: i64,
    pool: Option<&RunPoolConfig>,
) -> Vec<String> {
    let ranged = ["sniper", "caster", "support", "medic"];
    let melee = ["pioneer", "warrior", "tank", "special"];
    let professions = match group {
        "recruit_group_m3" => melee.to_vec(),
        "recruit_group_m8" => ranged.into_iter().chain(melee).collect(),
        _ => ranged.to_vec(),
    };
    let ids: Vec<_> = professions
        .into_iter()
        .map(|profession| format!("{theme}_recruit_ticket_{profession}"))
        .collect();
    (0..2)
        .flat_map(|slot| {
            pick_pool_n(
                seed(now, theme, &format!("{group}|{slot}")),
                &ids,
                1,
                pool,
                PoolKind::RecruitTicket,
            )
        })
        .collect()
}

fn default_task<'a>(detail: &Record<'a>, id: &str) -> Option<Record<'a>> {
    let challenge = scrap::row(detail, "Challenges", id)?;
    scrap::row(
        &challenge,
        "ChallengeTasks",
        challenge.str("DefaultTaskId")?,
    )
}

pub(in crate::rlv2) fn opening_mission(detail: &Record<'_>, mode: &str, id: &str) -> Option<Value> {
    if mode != CHALLENGE {
        return None;
    }
    let task = default_task(detail, id)?;
    let params = task.list("CompletionParams")?;
    let count: i64 = params.str(0)?.parse().ok()?;
    Some(json!([{"tmpl":task.str("CompletionClass")?,"progress":[0,count]}]))
}

pub(in crate::rlv2) fn progress(
    pkg: &Package,
    current: &Value,
    player: &mut Value,
    event: &str,
    argument: &str,
    amount: i64,
) {
    if investigation(current).is_none()
        || amount <= 0
        || player["innerMission"][0]["tmpl"].as_str() != Some(event)
    {
        return;
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return;
    };
    let id = current["game"]["predefined"].as_str().unwrap_or_default();
    let Some(params) = default_task(&detail, id).and_then(|task| task.list("CompletionParams"))
    else {
        return;
    };
    if params
        .str(1)
        .is_some_and(|allowed| !allowed.split(',').any(|item| item == argument))
    {
        return;
    }
    let before = player["innerMission"][0]["progress"][0]
        .as_i64()
        .unwrap_or_default();
    let after = if event == "ZONE_ENTER" {
        before.max(amount)
    } else {
        before.saturating_add(amount)
    };
    player["innerMission"][0]["progress"][0] = json!(after);
}

fn profession<'a>(pkg: &'a Package, char_id: &str) -> Option<&'a str> {
    let value = pkg
        .record(
            crate::char_ops::CHARACTER_TABLE,
            crate::char_ops::CHARS_CONTAINER,
            char_id,
        )?
        .i64("Profession")?;
    pkg.enum_name("enum__Torappu_ProfessionCategory", value)
}

pub(in crate::rlv2) fn recruit(pkg: &Package, current: &Value, player: &mut Value, char_id: &str) {
    if investigation(current) == Some(2) {
        if let Some(profession) = profession(pkg, char_id) {
            progress(pkg, current, player, "CHAR_RECRUIT", profession, 1);
        }
    }
}

pub(in crate::rlv2) fn record_squad(state: &mut PlayerState, squad: &Value) -> Result<(), RuleError> {
    let current = state.get(&["rlv2", "current"]).unwrap_or_default();
    if matches!(investigation(&current), Some(11 | 12)) {
        let ids = super::super::jiyuan_mechanics::squad_members(squad);
        crate::ext::ext_set(state, &["rlv2", "battle", "investigationSquad"], json!(ids))?;
    }
    Ok(())
}

pub(in crate::rlv2) fn finish_investigation(
    pkg: &Package,
    current: &Value,
    player: &mut Value,
    battle: &Value,
    ending: &str,
) {
    let Some(id) = investigation(current) else {
        return;
    };
    if id == 8 {
        progress(pkg, current, player, "ENDING_PASS", ending, 1);
        return;
    }
    if !matches!(id, 11 | 12) {
        return;
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return;
    };
    let id = current["game"]["predefined"].as_str().unwrap_or_default();
    let Some(params) = default_task(&detail, id).and_then(|task| task.list("CompletionParams"))
    else {
        return;
    };
    let Some(required) = params.str(3).and_then(|num| num.parse::<usize>().ok()) else {
        return;
    };
    let actual = battle["investigationSquad"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|id| current["troop"]["chars"][id]["charId"].as_str())
        .filter_map(|id| profession(pkg, id))
        .filter(|&role| Some(role) == params.str(2))
        .count();
    if actual >= required {
        progress(pkg, current, player, "ENDING_PROFESSION_PASS", ending, 1);
    }
}

pub(in crate::rlv2) fn record_month_floor(
    state: &mut PlayerState,
    current: &Value,
    pkg: &Package,
    floor: i64,
) -> Result<(), RuleError> {
    if current["game"]["theme"].as_str() != Some(THEME)
        || current["game"]["mode"].as_str() != Some(MONTH_TEAM)
        || !(1..=7).contains(&floor)
    {
        return Ok(());
    }
    let Some(id) = current["game"]["predefined"].as_str() else {
        return Ok(());
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(());
    };
    let Some(row) = scrap::row(&detail, "MonthSquad", id) else {
        return Ok(());
    };
    if let Some(chat) = row.str("ChatId").filter(|chat| !chat.is_empty()) {
        let path = ["rlv2", "outer", THEME, "collect", "chat", chat];
        if floor > state.get_i64(&path).unwrap_or(0) {
            state.set_i64(&path, floor)?;
        }
    }
    Ok(())
}

fn assign_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    definition: &Record<'_>,
    key: &str,
) -> Result<Vec<Value>, RuleError> {
    let rewards = definition
        .list(key)
        .map(|list| RewardBundle::from_list(pkg, list))
        .unwrap_or_default();
    grant_rewards_with_chars(state, pkg, now, &rewards)?;
    Ok(rewards
        .iter()
        .map(|r| json!({"id":r.id,"count":r.count,"type":r.item_type}))
        .collect())
}

pub(crate) fn settle_challenge(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    outer: &mut Value,
    brief: &Value,
) -> Result<Option<Value>, RuleError> {
    let Some(id) = brief["predefined"].as_str() else {
        return Ok(None);
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(None);
    };
    let Some(challenge) = scrap::row(&detail, "Challenges", id) else {
        return Ok(None);
    };
    let before = completed(outer, id);
    let progress = brief["innerMissionProcess"].clone();
    let complete = !before
        && progress[0]
            .as_i64()
            .zip(progress[1].as_i64())
            .is_some_and(|(value, target)| target > 0 && value >= target);
    let items = if complete {
        let items = assign_rewards(state, pkg, now, &challenge, "Rewards")?;
        outer["challenge"]["reward"][id] = json!(1);
        outer["challenge"]["grade"][id] = json!(2);
        items
    } else {
        Vec::new()
    };
    sync_outer(pkg, outer, now);
    let progress = if before { Value::Null } else { progress };
    let tasks = if before || progress.is_null() {
        Vec::new()
    } else {
        vec![json!({"taskId":challenge.str("DefaultTaskId"),"progress":progress})]
    };
    Ok(Some(
        json!({"items":items,"before":before,"complete":complete,"tasks":tasks,
        "score":0,"isHighScore":false,"mission":{"before":before,"complete":complete,"process":progress}}),
    ))
}

pub(crate) fn settle_month_team(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    outer: &mut Value,
    current: &Value,
    points: i64,
    cap: i64,
) -> Result<Option<Value>, RuleError> {
    let Some(id) = current["game"]["predefined"].as_str() else {
        return Ok(None);
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(None);
    };
    let Some(row) = scrap::row(&detail, "MonthSquad", id) else {
        return Ok(None);
    };
    let target = row
        .str("ZoneId")
        .and_then(|id| id.strip_prefix("zone_"))
        .and_then(|id| id.parse::<i64>().ok())
        .unwrap_or(3);
    let reached = current["map"]["zones"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, zone)| {
            zone["id"]
                .as_str()?
                .strip_prefix("zone_")?
                .parse::<i64>()
                .ok()
        })
        .max()
        .unwrap_or(0);
    if reached > 0 {
        if let Some(chat) = row.str("ChatId").filter(|chat| !chat.is_empty()) {
            let previous = outer["collect"]["chat"][chat].as_i64().unwrap_or_default();
            outer["collect"]["chat"][chat] = json!(previous.max(reached));
        }
    }
    sync_outer(pkg, outer, now);
    let before = outer["monthTeam"]["reward"][id].as_i64() == Some(1);
    let complete = !before && reached >= target;
    let mut to = points;
    let items = if complete {
        let items = assign_rewards(state, pkg, now, &row, "Items")?;
        outer["monthTeam"]["reward"][id] = json!(1);
        if active_month(&row, now) && !topic_stored(pkg, now) {
            to = points
                .saturating_add(row.i64("TokenRewardNum").unwrap_or_default())
                .min(cap)
                .max(points);
        }
        items
    } else {
        Vec::new()
    };
    Ok(Some(
        json!({"bp":{"cnt":to-points,"from":points,"to":to},"gp":0,"items":items,
        "mission":{"before":before,"complete":complete,"process":[reached,target]}}),
    ))
}
