//! V1 实时校验入口。旧实现留在父模块中，仅用于解释历史 WAL。
//!
//! `data/crisis` 的场景目录可证明地图、选约、互斥组和风险分；其中的 playerDataDelta
//! 是参考账号快照，不能作为新玩家的解锁、货币或最高分种子。现存 cc0..cc12 没有商品、
//! 任务/积分奖励或可证的行动协议消耗定义，相关写入口必须拒绝，不能吞奖或免费解锁。

use super::*;

fn season_data(tables: &CrisisTables) -> Result<(&Value, &Value, &str), RuleError> {
    let data = tables
        .v1_data()
        .filter(|value| value.is_object())
        .ok_or_else(|| RuleError::bad_request("危机合约V1赛季数据缺失"))?;
    let season = data
        .get("seasonInfo")
        .and_then(Value::as_array)
        .and_then(|seasons| seasons.first())
        .filter(|value| value.is_object())
        .ok_or_else(|| RuleError::bad_request("危机合约V1当前赛季不存在"))?;
    let season_id = season
        .get("seasonId")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| RuleError::bad_request("危机合约V1赛季标识缺失"))?;
    Ok((data, season, season_id))
}

fn requested_season<'a>(tables: &'a CrisisTables, season_id: &str) -> Result<&'a str, RuleError> {
    let (_, _, current) = season_data(tables)?;
    if season_id != current {
        return Err(RuleError::bad_request("危机合约V1赛季不属于当前目录"));
    }
    Ok(current)
}

/// 当前外置目录只恢复了常驻图。不能把未知/轮换/训练图记到常驻 point 下。
fn stage_data<'a>(
    tables: &'a CrisisTables,
    stage_id: &str,
) -> Result<(&'a Value, &'a Value, &'a str), RuleError> {
    let (data, season, season_id) = season_data(tables)?;
    let stage = season
        .get("stages")
        .and_then(|stages| stages.get(stage_id))
        .filter(|stage| json_str(stage, "stageId") == stage_id)
        .ok_or_else(|| RuleError::bad_request("危机合约V1关卡不属于当前赛季"))?;
    if stage_id.trim().is_empty() || json_str(stage, "type") != "PERMANENT" {
        return Err(RuleError::bad_request("危机合约V1只恢复了常驻地图结算"));
    }
    let group = season
        .get("permStageGroup")
        .and_then(Value::as_array)
        .and_then(|groups| {
            groups
                .iter()
                .find(|group| json_str(group, "stageId") == stage_id)
        })
        .ok_or_else(|| RuleError::bad_request("危机合约V1关卡合约目录缺失"))?;
    Ok((data, group, season_id))
}

fn selection(
    state: &mut PlayerState,
    tables: &CrisisTables,
    stage_id: &str,
    runes: &[String],
    check_unlock: bool,
) -> Result<(String, i64), RuleError> {
    let (data, group, season_id) = stage_data(tables, stage_id)?;
    let definitions = data
        .get("stageRune")
        .and_then(|stages| stages.get(stage_id))
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::bad_request("危机合约V1关卡符文定义缺失"))?;
    let allowed = group
        .get("runeList")
        .and_then(Value::as_array)
        .ok_or_else(|| RuleError::bad_request("危机合约V1关卡符文列表缺失"))?;
    let saved = if check_unlock {
        state.get(&["crisis", "season", season_id, "permanent", "rune"])
    } else {
        None
    };
    let mut ids = BTreeSet::new();
    let mut mutex = BTreeSet::new();
    let mut total = 0i64;
    for rune_id in runes {
        if rune_id.trim().is_empty() || !ids.insert(rune_id.as_str()) {
            return Err(RuleError::bad_request("危机合约V1符文重复或标识为空"));
        }
        let entry = definitions
            .get(rune_id)
            .filter(|entry| json_str(entry, "id") == rune_id)
            .ok_or_else(|| RuleError::bad_request("危机合约V1符文不属于当前关卡"))?;
        let rule = allowed
            .iter()
            .find(|rule| json_str(rule, "runeId") == rune_id)
            .ok_or_else(|| RuleError::bad_request("危机合约V1符文不在当前关卡列表"))?;
        let points = entry
            .get("points")
            .and_then(Value::as_i64)
            .filter(|points| *points >= 0)
            .ok_or_else(|| RuleError::bad_request("危机合约V1符文风险定义非法"))?;
        match entry.get("mutexGroupKey") {
            Some(Value::String(group)) if !group.is_empty() => {
                if !mutex.insert(group.as_str()) {
                    return Err(RuleError::bad_request("危机合约V1选择了互斥符文"));
                }
            }
            None | Some(Value::Null) | Some(Value::String(_)) => {}
            _ => return Err(RuleError::bad_request("危机合约V1符文互斥定义非法")),
        }
        if check_unlock {
            let unlock = rule
                .get("unlockPercent")
                .and_then(Value::as_i64)
                .filter(|unlock| *unlock >= 0)
                .ok_or_else(|| RuleError::bad_request("危机合约V1符文解锁定义缺失"))?;
            let status = saved.as_ref().and_then(|saved| saved.get(rune_id));
            // 0 门槛符文可以不建存档条目；其余必须有真实已解锁记录。绝不照抄参考账号快照。
            if status.is_some_and(|status| status.as_i64() != Some(3))
                || (unlock > 0 && status.is_none())
            {
                return Err(RuleError::bad_request("危机合约V1符文尚未解锁"));
            }
        }
        total = total
            .checked_add(points)
            .ok_or_else(|| RuleError::bad_request("危机合约V1总风险溢出"))?;
    }
    Ok((season_id.to_string(), total))
}

/// 校验当前赛季/关卡、符文归属、重复、互斥与已知解锁记录后，建立独立战斗凭证。
pub fn v1_battle_start_live(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    stage_id: &str,
    runes: &[String],
    used_assist: bool,
    battle_id: &str,
) -> Result<CrisisBattleStart, RuleError> {
    let mut draft = state.fork();
    discard_obsolete_pending(&mut draft, tables)?;
    let out = start(
        &mut draft,
        tables,
        now,
        stage_id,
        runes,
        used_assist,
        battle_id,
    )?;
    *state = draft;
    Ok(out)
}

fn start(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    stage_id: &str,
    runes: &[String],
    used_assist: bool,
    battle_id: &str,
) -> Result<CrisisBattleStart, RuleError> {
    if battle_id.trim().is_empty() {
        return Err(RuleError::internal("危机合约V1未分配战斗标识"));
    }
    if ["v1Pending", "v2Pending"]
        .iter()
        .any(|key| ext_get(state, &["crisis", key]).is_some_and(|pending| !pending.is_null()))
    {
        return Err(RuleError::bad_request("已有未结束的危机合约战斗"));
    }
    let (season_id, total_risks) = selection(state, tables, stage_id, runes, true)?;
    let login_time = crate::tower::login_time_of(state);
    ext_set(
        state,
        &["crisis", "v1Pending"],
        json!({
            "version": 1,
            "kind": PENDING_V1,
            "battleId": battle_id,
            "seasonId": season_id,
            "stageId": stage_id,
            "rune": runes,
            "totalRisks": total_risks,
            "usedAssist": used_assist,
            "loginTime": login_time,
            "ts": now,
        }),
    )?;
    Ok(CrisisBattleStart { total_risks })
}

fn checked_pending(state: &mut PlayerState, tables: &CrisisTables) -> Result<Value, RuleError> {
    let pending = ext_get(state, &["crisis", "v1Pending"])
        .filter(|pending| {
            json_str(pending, "kind") == PENDING_V1
                && pending.get("version").and_then(Value::as_i64) == Some(1)
                && !json_str(pending, "battleId").is_empty()
        })
        .ok_or_else(|| RuleError::bad_request("危机合约V1没有可结算的战斗凭证"))?;
    let runes: Vec<String> = serde_json::from_value(
        pending
            .get("rune")
            .cloned()
            .ok_or_else(|| RuleError::bad_request("危机合约V1凭证缺少符文列表"))?,
    )
    .map_err(|_| RuleError::bad_request("危机合约V1凭证符文列表非法"))?;
    let (season_id, score) =
        selection(state, tables, json_str(&pending, "stageId"), &runes, false)?;
    if json_str(&pending, "seasonId") != season_id
        || pending.get("totalRisks").and_then(Value::as_i64) != Some(score)
        || pending.get("usedAssist").and_then(Value::as_bool).is_none()
        || pending.get("loginTime").and_then(Value::as_i64).is_none()
        || pending.get("ts").and_then(Value::as_i64).is_none()
    {
        return Err(RuleError::bad_request("危机合约V1凭证与当前赛季不匹配"));
    }
    Ok(pending)
}

/// 必须有对应开局凭证和同 battleId 的合法加密战报，坏请求保留凭证供重试。
pub fn v1_battle_finish_live(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    battle_data: Option<&str>,
) -> Result<CrisisV1Finish, RuleError> {
    let pending = checked_pending(state, tables)?;
    let data = battle_data
        .filter(|data| !data.trim().is_empty())
        .ok_or_else(|| RuleError::bad_request("危机合约V1战斗数据缺失"))?;
    let report = crate::tower::decrypt_battle_data(data, json_i64(&pending, "loginTime"))
        .map_err(|_| RuleError::bad_request("危机合约V1战斗数据解密失败"))?;
    if report.get("battleId").and_then(Value::as_str)
        != pending.get("battleId").and_then(Value::as_str)
    {
        return Err(RuleError::bad_request("危机合约V1战斗标识不匹配"));
    }
    // 2.7.71 与真实 PC dump 的 PlayerBattleRank 均为 FAIL=1/PASS=2/COMPLETE=3。
    // 不采用与真实 DLL 冲突的另一份提取资料中的 0/1/2 值。
    let rank = report
        .get("completeState")
        .and_then(Value::as_i64)
        .filter(|rank| (1..=3).contains(rank))
        .ok_or_else(|| RuleError::bad_request("危机合约V1战斗完成状态非法"))?;
    settle(state, tables, now, rank == 3)
}

fn settle(
    state: &mut PlayerState,
    tables: &CrisisTables,
    _now: i64,
    cleared: bool,
) -> Result<CrisisV1Finish, RuleError> {
    let pending = checked_pending(state, tables)?;
    let season_id = json_str(&pending, "seasonId");
    let before = state
        .get(&["crisis", "season", season_id, "permanent", "point"])
        .and_then(|point| point.as_i64())
        .unwrap_or(-1);
    let score = if cleared {
        json_i64(&pending, "totalRisks")
    } else {
        0
    };
    let after = if cleared { before.max(score) } else { before };
    if cleared {
        let mut root = read_crisis(state);
        let season = ensure_v1_season(&mut root, season_id);
        season["permanent"]["point"] = json!(after);
        let challenge = &mut season["permanent"]["challenge"];
        challenge["topPoint"] = json!(json_i64(challenge, "topPoint").max(score));
        store_crisis(state, &root)?;
        if pending.get("usedAssist").and_then(Value::as_bool) == Some(true) {
            crate::medal_progress::record_crisis_assist(state, "CrisisUseAssist", season_id);
        }
    }
    ext_remove(state, &["crisis", "v1Pending"])?;
    Ok(CrisisV1Finish {
        score,
        before,
        after,
        cleared,
    })
}

/// 没有商品定义，拒绝交易且不写购买计数、货币或库存。
pub fn v1_buy_goods_live(
    _state: &mut PlayerState,
    good_id: &str,
    count: i64,
) -> Result<CrisisEmptyOutcome, RuleError> {
    if good_id.trim().is_empty() || count <= 0 {
        return Err(RuleError::bad_request("危机合约V1商品或数量非法"));
    }
    Err(RuleError::bad_request(
        "危机合约V1官方商品目录缺失，无法购买",
    ))
}

/// 缺少任务奖励定义时不能只写领取时间戳吞掉应发奖励。
pub fn v1_challenge_reward_task_live(
    _state: &mut PlayerState,
    tables: &CrisisTables,
    _now: i64,
    season_id: &str,
    task_id: &str,
) -> Result<CrisisEmptyOutcome, RuleError> {
    requested_season(tables, season_id)?;
    if task_id.trim().is_empty() {
        return Err(RuleError::bad_request("危机合约V1任务标识不能为空"));
    }
    Err(RuleError::bad_request(
        "危机合约V1任务奖励定义缺失，无法领取",
    ))
}

pub fn v1_challenge_reward_point_live(
    _state: &mut PlayerState,
    tables: &CrisisTables,
    _now: i64,
    season_id: &str,
    point_id: &str,
) -> Result<CrisisEmptyOutcome, RuleError> {
    requested_season(tables, season_id)?;
    if point_id.parse::<u32>().is_err() {
        return Err(RuleError::bad_request("危机合约V1积分档标识非法"));
    }
    Err(RuleError::bad_request(
        "危机合约V1积分奖励定义缺失，无法领取",
    ))
}

pub fn v1_challenge_reward_all_live(
    _state: &mut PlayerState,
    tables: &CrisisTables,
    _now: i64,
    season_id: &str,
) -> Result<CrisisEmptyOutcome, RuleError> {
    requested_season(tables, season_id)?;
    Err(RuleError::bad_request(
        "危机合约V1积分奖励定义缺失，无法领取",
    ))
}

/// 仅确认目录中已知且玩家确有的 map 记录，不凭请求创建地图或修改 rank。
pub fn v1_unlock_map_rank_live(
    state: &mut PlayerState,
    tables: &CrisisTables,
    map_id: &str,
) -> Result<CrisisEmptyOutcome, RuleError> {
    let (_, season, _) = season_data(tables)?;
    let known = season
        .get("stages")
        .and_then(Value::as_object)
        .is_some_and(|stages| {
            stages
                .values()
                .any(|stage| json_str(stage, "mapId") == map_id)
        });
    if map_id.trim().is_empty() || !known {
        return Err(RuleError::bad_request("危机合约V1地图不属于当前赛季"));
    }
    let entry = state
        .get(&["crisis", "map", map_id])
        .filter(|entry| {
            entry
                .get("rank")
                .and_then(Value::as_i64)
                .is_some_and(|rank| rank >= 0)
        })
        .ok_or_else(|| RuleError::bad_request("危机合约V1玩家地图记录不存在"))?;
    match entry.get("confirmed").and_then(Value::as_i64) {
        Some(1) => Ok(CrisisEmptyOutcome::default()),
        Some(0) => {
            let changed = state.set_value(&["crisis", "map", map_id, "confirmed"], json!(1))?;
            Ok(CrisisEmptyOutcome {
                changed,
                ..CrisisEmptyOutcome::default()
            })
        }
        _ => Err(RuleError::bad_request("危机合约V1地图确认状态非法")),
    }
}

/// 已解锁符文的重复确认幂等；尚未恢复行动协议的可证解锁条件/消耗，不能免费置 3。
pub fn v1_unlock_rune_live(
    state: &mut PlayerState,
    tables: &CrisisTables,
    season_id: &str,
    rune_id: &str,
) -> Result<CrisisEmptyOutcome, RuleError> {
    requested_season(tables, season_id)?;
    let (_, season, _) = season_data(tables)?;
    let stage_id = season
        .get("permStageGroup")
        .and_then(Value::as_array)
        .and_then(|groups| {
            groups.iter().find(|group| {
                group
                    .get("runeList")
                    .and_then(Value::as_array)
                    .is_some_and(|runes| {
                        runes.iter().any(|rune| json_str(rune, "runeId") == rune_id)
                    })
            })
        })
        .map(|group| json_str(group, "stageId"))
        .ok_or_else(|| RuleError::bad_request("危机合约V1符文不属于当前赛季"))?;
    selection(state, tables, stage_id, &[rune_id.to_string()], false)?;
    if state
        .get(&["crisis", "season", season_id, "permanent", "rune", rune_id])
        .and_then(|rune| rune.as_i64())
        == Some(3)
    {
        return Ok(CrisisEmptyOutcome::default());
    }
    Err(RuleError::bad_request(
        "危机合约V1符文解锁条件与消耗定义缺失，无法解锁",
    ))
}
