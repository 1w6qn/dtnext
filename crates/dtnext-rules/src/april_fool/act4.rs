//! 主播 U：素材取自战报的 MATERIAL 计数，直播按官方 Lua 的顺序重算。
//!
//! 依据：Act4funLiveData/LiveValueModel/LivePhotoCardData*.lua、ActFun4MainDlg.lua，
//! 以及 FunLiveGameMode.FunLiveLogEvent、PlayerActFun4 和 ActivityTable.Act4FunData。
//! 相机成长依据 PRTS 修炼手册，等级读取官方内容包；粉丝收益仍缺少公式。

use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::{grant::RewardBundle, RuleError};

use super::{dict, fun_data, grant, integer, text};

const USER: [&str; 2] = ["aprilFool", "act4fun"];
const PENDING: [&str; 4] = ["dnExt", "aprilFool", "act4fun", "live"];
const VALUE_IDS: [&str; 3] = ["liveValue_1", "liveValue_2", "liveValue_3"];
const MAX_MATERIALS: usize = 1024;

fn data(pkg: &Package) -> Result<Record<'_>, RuleError> {
    fun_data(pkg)?
        .table("Act4FunData")
        .ok_or_else(|| RuleError::internal("缺少 Act4FunData"))
}

fn constant<'a>(data: Record<'a>) -> Result<Record<'a>, RuleError> {
    data.table("Constant")
        .ok_or_else(|| RuleError::internal("缺少 Act4FunData.Constant"))
}

fn entries<'a>(record: Record<'a>, field: &str) -> Vec<(String, Record<'a>)> {
    let Some(list) = record.list(field) else {
        return Vec::new();
    };
    let mut entries = (0..list.len())
        .filter_map(|index| {
            let item = list.table(index)?;
            Some((item.str("Key")?.to_string(), item.table("Value")?))
        })
        .collect::<Vec<_>>();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

fn set_missing(state: &mut PlayerState, path: &[&str], value: Value) -> Result<(), RuleError> {
    if state.get(path).is_none_or(|old| old.is_null()) {
        state.set_value(path, value)?;
    }
    Ok(())
}

// 官方 MissionDatas 只有展示文本，没有条件表达式；编号/目标由官方任务描述及存档对应。
// 新内容包出现新任务时不猜测其目标，须补齐对应条件。
fn mission_target(id: &str, stage_count: i64) -> Result<i64, RuleError> {
    match id {
        "mission_1" => Ok(1),
        "mission_2" => Ok(2),
        "mission_3" => Ok(stage_count),
        "mission_4" => Ok(3),
        "mission_5" => Ok(4),
        "mission_6" => Ok(5),
        "mission_7" => Ok(6),
        _ => Err(RuleError::internal(format!("未确认的主播 U 任务: {id}"))),
    }
}

fn stage_ids(data: Record<'_>) -> Result<Vec<String>, RuleError> {
    let study = constant(data)?.str("StudyStageId").unwrap_or("");
    Ok(entries(data, "StageExtraDatas")
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| id != study)
        .collect())
}

fn camera_levels(data: Record<'_>) -> Result<Vec<i64>, RuleError> {
    let mut levels = entries(data, "TokenLevelInfos")
        .iter()
        .filter_map(|(_, info)| info.i64("TokenLevelNum"))
        .filter(|level| *level > 0)
        .collect::<Vec<_>>();
    levels.sort_unstable();
    levels.dedup();
    if levels.is_empty() {
        return Err(RuleError::internal("缺少主播 U 相机等级表"));
    }
    Ok(levels)
}

fn refresh_camera(state: &mut PlayerState, data: Record<'_>) -> Result<(), RuleError> {
    // [PRTS-A4-CAMERA-01] https://prts.wiki/w/愚人节活动/2023#照相技术
    // 修炼手册：通过完成直播提升照相技术，每完成过一次结局提升 1 级。
    // 没有“首次/新结局”限定，因此按有效完播数 posts 解释，重复结局同样计数；
    // 此处为手册文字的语义解释，尚无重复同结局前后抓包作进一步验证。
    let levels = camera_levels(data)?;
    let completed = state
        .get_i64(&[USER[0], USER[1], "posts"])
        .unwrap_or(0)
        .max(0);
    // [PRTS-A4-CAMERA-02] https://prts.wiki/w/愚人节活动/2023#照相技术
    // 手册的 1～7 级表与 Package.TokenLevelInfos 对应。
    // 从初始等级逐项提升并停在内容包末级，不另写等级上限；同时补齐旧实现漏加的等级。
    let index = usize::try_from(completed)
        .unwrap_or(usize::MAX)
        .min(levels.len() - 1);
    let earned = levels[index];
    let path = [USER[0], USER[1], "cameraLv"];
    let previous = state.get_i64(&path).unwrap_or(levels[0]);
    if earned > previous {
        state.set_i64(&path, earned)?;
    }
    Ok(())
}

pub(super) fn initialize(state: &mut PlayerState, pkg: &Package) -> Result<(), RuleError> {
    let data = data(pkg)?;
    set_missing(state, &USER, json!({}))?;
    for field in ["stages", "liveEndings", "missions"] {
        set_missing(state, &[USER[0], USER[1], field], json!({}))?;
    }
    let initial_camera = camera_levels(data)?[0];
    set_missing(
        state,
        &[USER[0], USER[1], "cameraLv"],
        json!(initial_camera),
    )?;
    set_missing(state, &[USER[0], USER[1], "fans"], json!(0))?;
    set_missing(state, &[USER[0], USER[1], "posts"], json!(0))?;
    for (id, _) in entries(data, "StageExtraDatas") {
        set_missing(state, &[USER[0], USER[1], "stages", &id], json!({}))?;
        set_missing(state, &[USER[0], USER[1], "stages", &id, "state"], json!(0))?;
        set_missing(
            state,
            &[USER[0], USER[1], "stages", &id, "liveTimes"],
            json!(0),
        )?;
    }
    let stage_count = stage_ids(data)?.len() as i64;
    for (id, _) in entries(data, "MissionDatas") {
        let target = mission_target(&id, stage_count)?;
        set_missing(state, &[USER[0], USER[1], "missions", &id], json!({}))?;
        for (field, value) in [
            ("value", json!(0)),
            ("target", json!(target)),
            ("finished", json!(false)),
            ("hasRecv", json!(false)),
        ] {
            set_missing(state, &[USER[0], USER[1], "missions", &id, field], value)?;
        }
    }
    refresh_camera(state, data)?;
    refresh_missions(state, data)
}

fn refresh_missions(state: &mut PlayerState, data: Record<'_>) -> Result<(), RuleError> {
    let formal = stage_ids(data)?;
    let posts = state
        .get_i64(&[USER[0], USER[1], "posts"])
        .unwrap_or(0)
        .max(0);
    let visited = formal
        .iter()
        .filter(|id| {
            state
                .get_i64(&[USER[0], USER[1], "stages", id, "liveTimes"])
                .unwrap_or(0)
                > 0
        })
        .count() as i64;
    for (id, _) in entries(data, "MissionDatas") {
        let target = mission_target(&id, formal.len() as i64)?;
        let value = if id == "mission_3" { visited } else { posts }.min(target);
        let path = [USER[0], USER[1], "missions", &id, "value"];
        // 旧存档可能已达成；初始化与后续刷新都不能回退既有任务进度。
        let value = value.max(state.get_i64(&path).unwrap_or(0));
        state.set_i64(&path, value)?;
        if value >= target && target > 0 {
            state.set_value(
                &[USER[0], USER[1], "missions", &id, "finished"],
                json!(true),
            )?;
        }
    }
    Ok(())
}

fn normal_material(data: Record<'_>, stage_id: &str, inst_id: i64) -> Result<Value, RuleError> {
    let (id, normal) = entries(data, "NormalMatDict")
        .into_iter()
        .find(|(_, item)| item.str("StageId") == Some(stage_id))
        .ok_or_else(|| RuleError::internal("关卡缺少普通直播素材"))?;
    let effects = normal
        .list("EffectInfos")
        .ok_or_else(|| RuleError::internal("普通直播素材缺少属性"))?;
    // 当前官方表仅包含 NEG，按实际表选择，不能给出客户端无法查到的 POS。
    let has_negative_effect = (0..effects.len())
        .filter_map(|i| effects.table(i))
        .any(|entry| entry.i64("Key") == Some(1));
    if !has_negative_effect {
        return Err(RuleError::internal("未确认的普通素材属性映射"));
    }
    // Act4funLivePageDlg:_GetTestPlayerLiveData 证明 ±10000 是客户端支持的强度。
    // 官服分布未公开，采用该样例的最小负强度；不声称复现官服随机分布。
    // [PRTS-A4-PHOTO-GAP-01] https://prts.wiki/w/愚人节活动/2023#明日方舟×主播U：全能系美少女勇闯泰拉大陆！
    // 修炼手册仅说明普通照片的状态走向不可预测，没有给出强度区间或概率，无法据此恢复分布。
    // MATERIAL 首段是日志标识，绝不能把它当作 addon 或让请求直接指定强度。
    let addon = -10_000;
    Ok(
        json!({"instId": inst_id, "materialId": id, "materialType": 0,
        "normalEffect": {"sign": 1, "addon": addon}}),
    )
}

fn materials_from_report(
    data: Record<'_>,
    stage_id: &str,
    report: &Value,
) -> Result<Vec<Value>, RuleError> {
    let extra = report.pointer("/battleData/stats/extraBattleInfo");
    let Some(extra) = extra.filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    let extra = extra
        .as_object()
        .ok_or_else(|| RuleError::bad_request("extraBattleInfo 必须为对象"))?;
    let specials = entries(data, "SpMatDict");
    let mut logs = extra
        .iter()
        .filter(|(key, _)| key.ends_with(",MATERIAL"))
        .collect::<Vec<_>>();
    logs.sort_by(|a, b| a.0.cmp(b.0));
    let mut materials = Vec::new();
    for (key, count) in logs {
        let fields = key.split(',').collect::<Vec<_>>();
        if fields.len() != 3 || fields[0].is_empty() || fields[1].is_empty() {
            return Err(RuleError::bad_request("未知的直播素材日志格式"));
        }
        let count = count
            .as_u64()
            .filter(|count| *count <= MAX_MATERIALS as u64)
            .ok_or_else(|| RuleError::bad_request("非法直播素材计数"))?
            as usize;
        if materials.len().saturating_add(count) > MAX_MATERIALS {
            return Err(RuleError::bad_request("直播素材过多"));
        }
        for _ in 0..count {
            let inst_id = materials.len() as i64 + 1;
            let material = if fields[1] == "normal_event" {
                normal_material(data, stage_id, inst_id)?
            } else {
                let (id, _) = specials
                    .iter()
                    .find(|(_, item)| {
                        item.str("StageId") == Some(stage_id)
                            && item.str("SpLiveEveId") == Some(fields[1])
                    })
                    .ok_or_else(|| RuleError::bad_request("直播素材事件不属于本关卡"))?;
                json!({"instId": inst_id, "materialId": id, "materialType": 1, "normalEffect": null})
            };
            materials.push(material);
        }
    }
    Ok(materials)
}

pub(super) fn battle_finish(
    state: &mut PlayerState,
    pkg: &Package,
    _now: i64,
    stage_id: &str,
    battle_id: &str,
    report: &Value,
    complete_state: i64,
) -> Result<Value, RuleError> {
    let data = data(pkg)?;
    let constants = constant(data)?;
    let materials = if complete_state >= 2 {
        materials_from_report(data, stage_id, report)?
    } else {
        Vec::new()
    };
    let study = constants.str("StudyStageId").unwrap_or("");
    let minimum = constants.i64("LiveMatAmtLowerLimit").unwrap_or(0);
    let can_live = stage_id != study && minimum > 0 && materials.len() as i64 >= minimum;
    let live_id = if can_live { battle_id } else { "" };
    // 新一场结算取代之前未完成的直播，避免旧素材跨战斗复用。
    state.remove_value(&PENDING)?;
    if can_live {
        state.set_value(
            &PENDING,
            json!({"liveId": live_id, "stageId": stage_id, "materials": materials}),
        )?;
    }
    // liveTimes / posts 属于直播完成计数，拍照战斗结束并不推进任务。
    Ok(json!({"liveId": live_id, "materials": materials}))
}

fn effect(data: Record<'_>, effect_id: &str) -> Result<[i64; 3], RuleError> {
    let effect = dict(data, "ValueEffectInfoDict", effect_id)
        .ok_or_else(|| RuleError::internal(format!("未知直播效果: {effect_id}")))?;
    let mut result = [0; 3];
    if let Some(params) = effect.list("EffectParams") {
        for index in 0..params.len() {
            let entry = params
                .table(index)
                .ok_or_else(|| RuleError::internal("无效直播效果表"))?;
            if let Some(index) = VALUE_IDS
                .iter()
                .position(|id| entry.str("Key") == Some(*id))
            {
                result[index] = entry.i64("Value").unwrap_or(0);
            }
        }
    }
    Ok(result)
}

fn material_effect(data: Record<'_>, material: &Value) -> Result<[i64; 3], RuleError> {
    let id = text(material, "materialId")?;
    if integer(material, "materialType")? == 1 {
        let info =
            dict(data, "SpMatDict", id).ok_or_else(|| RuleError::internal("特殊素材配置缺失"))?;
        return effect(data, info.str("ValueEffectId").unwrap_or(""));
    }
    let info =
        dict(data, "NormalMatDict", id).ok_or_else(|| RuleError::internal("普通素材配置缺失"))?;
    let normal = material
        .get("normalEffect")
        .ok_or_else(|| RuleError::internal("普通素材效果缺失"))?;
    let sign = match normal.get("sign").and_then(Value::as_i64) {
        Some(sign @ (0 | 1)) => sign,
        _ => return Err(RuleError::internal("普通素材属性无效")),
    };
    let effects = info
        .list("EffectInfos")
        .ok_or_else(|| RuleError::internal("普通素材属性表缺失"))?;
    let effect = (0..effects.len())
        .filter_map(|i| effects.table(i))
        .find(|item| item.i64("Key").unwrap_or(0) == sign)
        .and_then(|item| item.table("Value"))
        .ok_or_else(|| RuleError::internal("普通素材效果映射缺失"))?;
    let index = VALUE_IDS
        .iter()
        .position(|id| effect.str("ValueId") == Some(*id))
        .ok_or_else(|| RuleError::internal("未知直播属性"))?;
    let mut result = [0; 3];
    result[index] = integer(normal, "addon")?;
    Ok(result)
}

fn apply_effect(values: &mut [i64; 3], delta: [i64; 3]) -> Result<(), RuleError> {
    for index in 0..3 {
        values[index] = values[index]
            .checked_add(delta[index])
            .ok_or_else(|| RuleError::bad_request("直播属性溢出"))?;
    }
    Ok(())
}

fn break_ending(
    data: Record<'_>,
    values: [i64; 3],
    limit: i64,
) -> Result<Option<String>, RuleError> {
    // 固定顺序避免 Lua pairs / HashMap 遍历顺序影响 WAL 重放。
    for (index, id) in VALUE_IDS.iter().enumerate() {
        let field = if values[index] >= limit {
            "HighEndingId"
        } else if values[index] <= -limit {
            "LowEndingId"
        } else {
            continue;
        };
        let info = dict(data, "LiveValueInfoDict", id)
            .ok_or_else(|| RuleError::internal("直播属性配置缺失"))?;
        let ending = info
            .str(field)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RuleError::internal("直播结局配置缺失"))?;
        return Ok(Some(ending.to_string()));
    }
    Ok(None)
}

fn live_settle(state: &mut PlayerState, pkg: &Package, args: &Value) -> Result<Value, RuleError> {
    let data = data(pkg)?;
    let live_id = text(args, "liveId")?;
    let pending = state
        .get(&PENDING)
        .ok_or_else(|| RuleError::bad_request("没有待结算的直播"))?;
    if pending.get("liveId").and_then(Value::as_str) != Some(live_id) {
        return Err(RuleError::bad_request("直播凭证不匹配"));
    }
    let stage = text(&pending, "stageId")?;
    let materials = pending
        .get("materials")
        .and_then(Value::as_array)
        .ok_or_else(|| RuleError::internal("直播素材状态损坏"))?;
    let process = args
        .get("process")
        .and_then(Value::as_array)
        .ok_or_else(|| RuleError::bad_request("process 必须为数组"))?;
    let constants = constant(data)?;
    let max_turn = constants
        .i64("LiveTurnUpperLimit")
        .filter(|value| *value > 0)
        .ok_or_else(|| RuleError::internal("直播回合上限无效"))? as usize;
    let limit = constants
        .i64("LiveValueAbsLimit")
        .filter(|value| *value > 0)
        .ok_or_else(|| RuleError::internal("直播属性上限无效"))?;
    if process.is_empty() || process.len() > max_turn || process.len() > materials.len() {
        return Err(RuleError::bad_request("直播回合数无效"));
    }
    let material_map = materials
        .iter()
        .map(|m| Ok((integer(m, "instId")?, m)))
        .collect::<Result<BTreeMap<_, _>, RuleError>>()?;
    let mut values = [0; 3];
    let mut used = BTreeSet::new();
    let mut used_sc = BTreeSet::new();
    let mut ending = None;
    for turn in process {
        if ending.is_some() {
            return Err(RuleError::bad_request("直播结束后仍有回合"));
        }
        let inst = integer(turn, "instId")?;
        if !used.insert(inst) {
            return Err(RuleError::bad_request("直播素材重复使用"));
        }
        let material = material_map
            .get(&inst)
            .ok_or_else(|| RuleError::bad_request("直播素材不属于本场"))?;
        apply_effect(&mut values, material_effect(data, material)?)?;
        ending = break_ending(data, values, limit)?;
        if let Some(sc) = turn.get("sc").filter(|v| !v.is_null()) {
            let sc = sc
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| RuleError::bad_request("sc 必须为非空字符串"))?;
            let info = dict(data, "SuperChatInfoDict", sc)
                .ok_or_else(|| RuleError::bad_request("未知 SuperChat"))?;
            let material_id = text(material, "materialId")?;
            let related = dict(data, "SpMatDict", material_id)
                .and_then(|mat| mat.str("AccordingSuperChatId"))
                .filter(|id| !id.is_empty());
            if related.is_some_and(|id| id != sc)
                || (related.is_none() && info.i64("ChatType").unwrap_or(0) != 0)
            {
                return Err(RuleError::bad_request("SuperChat 与素材不匹配"));
            }
            // ROLLED 组每场无放回抽取；RELATED 随其照片触发。
            if related.is_none() && !used_sc.insert(sc.to_string()) {
                return Err(RuleError::bad_request("SuperChat 重复使用"));
            }
            // Lua 先判照片是否越界，再决定是否执行已点选的 SC。
            if ending.is_none() {
                apply_effect(
                    &mut values,
                    effect(data, info.str("ValueEffectId").unwrap_or(""))?,
                )?;
                ending = break_ending(data, values, limit)?;
            }
        }
    }
    let ending = match ending {
        Some(ending) => ending,
        None if process.len() == max_turn => entries(data, "EndingDict")
            .into_iter()
            .find(|(_, info)| info.bool("IsGoodEnding").unwrap_or(false))
            .map(|(id, _)| id)
            .ok_or_else(|| RuleError::internal("缺少正常直播结局"))?,
        None => return Err(RuleError::bad_request("直播未达到结束条件")),
    };
    if dict(data, "EndingDict", &ending).is_none() {
        return Err(RuleError::internal("未知直播结局"));
    }
    let posts = state
        .get_i64(&[USER[0], USER[1], "posts"])
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| RuleError::bad_request("直播次数溢出"))?;
    let times_path = [USER[0], USER[1], "stages", stage, "liveTimes"];
    let times = state
        .get_i64(&times_path)
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| RuleError::bad_request("关卡直播次数溢出"))?;
    let ending_path = [USER[0], USER[1], "liveEndings", &ending];
    let ending_times = state
        .get_i64(&ending_path)
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| RuleError::bad_request("直播结局次数溢出"))?;
    state.set_i64(&times_path, times)?;
    state.set_i64(&[USER[0], USER[1], "posts"], posts)?;
    state.set_i64(&ending_path, ending_times)?;
    state.remove_value(&PENDING)?;
    refresh_camera(state, data)?;
    refresh_missions(state, data)?;
    Ok(json!({"ending": ending}))
}

fn recv_mission(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<Value, RuleError> {
    let data = data(pkg)?;
    refresh_missions(state, data)?;
    let mut collected = Vec::new();
    let mut rewards = Vec::new();
    // 官方请求是 {}，一次领取所有已完成未领取任务。
    for (id, mission) in entries(data, "MissionDatas") {
        let progress = state
            .get(&[USER[0], USER[1], "missions", &id])
            .unwrap_or(Value::Null);
        if progress.get("finished").and_then(Value::as_bool) != Some(true)
            || progress.get("hasRecv").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        let list = mission
            .list("Rewards")
            .ok_or_else(|| RuleError::internal("主播 U 任务缺少奖励表"))?;
        rewards.extend(RewardBundle::from_list(pkg, list));
        collected.push(id);
    }
    let items = grant(state, pkg, now, &rewards)?;
    for id in collected {
        state.set_value(&[USER[0], USER[1], "missions", &id, "hasRecv"], json!(true))?;
    }
    Ok(json!({"items": items}))
}

pub(super) fn command(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    action: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    match action {
        "liveSettle" => live_settle(state, pkg, args),
        "recvMission" => recv_mission(state, pkg, now),
        _ => Err(RuleError::bad_request("未知主播 U 请求")),
    }
}
