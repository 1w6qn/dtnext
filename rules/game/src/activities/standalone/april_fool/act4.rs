// 主播 U 的直播结算按客户端 Act4funLiveData 和 LiveValueModel 的顺序执行。

use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::prelude::*;
use dtnext_rules_drops::{allow_estimates, draw_mode, mode_pool};
use rand::{Rng, SeedableRng, rngs::StdRng, seq::SliceRandom};
use super::{dict, fun_data, grant, integer, text};

const USER: [&str; 2] = ["aprilFool", "act4fun"];
const PENDING: [&str; 4] = ["dnExt", "aprilFool", "act4fun", "live"];
const LAST_SETTLED: [&str; 4] = ["dnExt", "aprilFool", "act4fun", "lastSettledLive"];
const VALUE_IDS: [&str; 3] = ["liveValue_1", "liveValue_2", "liveValue_3"];
const MAX_MATERIALS: usize = 1024;
const CHAT_TYPE: &str = "enum__Torappu_Act4funSuperChatType";

fn data(pkg: &Package) -> RuleResult<Record<'_>> {
    fun_data(pkg)?.table("Act4FunData").or_internal("缺少 Act4FunData")
}

fn constant<'a>(data: Record<'a>) -> RuleResult<Record<'a>> {
    data.table("Constant").or_internal("缺少 Act4FunData.Constant")
}

fn entries<'a>(record: Record<'a>, field: &str) -> Vec<(String, Record<'a>)> {
    let mut entries = crate::activities::shared::tables::dictionary(record, field)
        .map(|(id, row)| (id.to_owned(), row))
        .collect::<Vec<_>>();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

// MissionDatas 只有展示文本，按已核对的任务编号匹配条件。
fn mission_target(id: &str, stage_count: i64) -> RuleResult<i64> {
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

fn stage_ids(data: Record<'_>) -> RuleResult<Vec<String>> {
    let study = constant(data)?.require_str("StudyStageId")?;
    Ok(entries(data, "StageExtraDatas")
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| id != study)
        .collect())
}

fn camera_levels(data: Record<'_>) -> RuleResult<Vec<i64>> {
    let mut levels = entries(data, "TokenLevelInfos")
        .iter()
        .filter_map(|(_, info)| info.i64("TokenLevelNum"))
        .filter(|level| *level > 0)
        .collect::<Vec<_>>();
    levels.sort_unstable();
    levels.dedup();
    RuleError::internal_if(levels.is_empty(), "缺少主播 U 相机等级表")?;
    Ok(levels)
}

fn refresh_camera(state: &mut PlayerState, data: Record<'_>) -> RuleResult {
    // PRTS「愚人节活动/2023」照相技术手册按完成结局次数升级。重复结局也计入的解释尚无抓包验证。
    let levels = camera_levels(data)?;
    let completed = state.get_i64_or_zero(&[USER[0], USER[1], "posts"])
        .max(0);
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

pub(super) fn initialize(state: &mut PlayerState, pkg: &Package) -> RuleResult {
    let data = data(pkg)?;
    state.set_if_missing_or_null(&USER, || json!({}))?;
    for field in ["stages", "liveEndings", "missions"] {
        state.set_if_missing_or_null(&[USER[0], USER[1], field], || json!({}))?;
    }
    let initial_camera = camera_levels(data)?[0];
    state.set_if_missing_or_null(&[USER[0], USER[1], "cameraLv"], || json!(initial_camera))?;
    state.set_if_missing_or_null(&[USER[0], USER[1], "fans"], || json!(0))?;
    state.set_if_missing_or_null(&[USER[0], USER[1], "posts"], || json!(0))?;
    for (id, _) in entries(data, "StageExtraDatas") {
        state.set_if_missing_or_null(&[USER[0], USER[1], "stages", &id], || json!({}))?;
        state.set_if_missing_or_null(&[USER[0], USER[1], "stages", &id, "state"], || json!(0))?;
        state.set_if_missing_or_null(&[USER[0], USER[1], "stages", &id, "liveTimes"], || json!(0))?;
    }
    let stage_count = stage_ids(data)?.len() as i64;
    for (id, _) in entries(data, "MissionDatas") {
        let target = mission_target(&id, stage_count)?;
        state.set_if_missing_or_null(&[USER[0], USER[1], "missions", &id], || json!({}))?;
        for (field, value) in [
            ("value", json!(0)),
            ("target", json!(target)),
            ("finished", json!(false)),
            ("hasRecv", json!(false)),
        ] {
            state.set_if_missing_or_null(&[USER[0], USER[1], "missions", &id, field], || value)?;
        }
    }
    refresh_camera(state, data)?;
    refresh_missions(state, data)
}

fn refresh_missions(state: &mut PlayerState, data: Record<'_>) -> RuleResult {
    let formal = stage_ids(data)?;
    let posts = state.get_i64_or_zero(&[USER[0], USER[1], "posts"])
        .max(0);
    let visited = formal
        .iter()
        .filter(|id| {
            state.get_i64_or_zero(&[USER[0], USER[1], "stages", id, "liveTimes"])
                > 0
        })
        .count() as i64;
    for (id, _) in entries(data, "MissionDatas") {
        let target = mission_target(&id, formal.len() as i64)?;
        let value = if id == "mission_3" { visited } else { posts }.min(target);
        let path = [USER[0], USER[1], "missions", &id, "value"];
        // 旧存档可能已达成；初始化与后续刷新都不能回退既有任务进度。
        let value = value.max(state.get_i64_or_zero(&path));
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

fn normal_material(
    pkg: &Package, data: Record<'_>,
    stage_id: &str,
    battle_id: &str,
    inst_id: i64,
) -> RuleResult<Value> {
    let (id, normal) = entries(data, "NormalMatDict")
        .into_iter()
        .find(|(_, item)| item.str("StageId") == Some(stage_id)).or_internal("关卡缺少普通直播素材")?;
    let effects = normal.list("EffectInfos").or_internal("普通直播素材缺少属性")?;
    let seed = crate::random::seeded_stage_drop(battle_id, stage_id, inst_id as usize);
    let mut rng = StdRng::seed_from_u64(seed);
    let (sign, addon) = if let Some(weights) = mode_pool(pkg, "act4fun.attribute", stage_id) {
        match draw_mode(weights, &mut rng) {
            Some(("positive", amount)) => (0, amount),
            Some(("negative", amount)) => (1, -amount),
            _ => return Err(RuleError::internal("直播素材效果配置无效")),
        }
    } else {
        RuleError::reject_if(!allow_estimates(pkg), "本关缺少普通直播素材分布，未结算或覆盖现有素材")?;
        // 客户端 Act4funLivePageDlg._GetTestPlayerLiveData 的示例分别抽取
        // 演出索引 sign 和属性变化 addon 的正负，直播实际加减只读 addon。
        let signs = [0, 1].into_iter().filter(|&s| effects.find_by_i64("Key", s).is_some())
            .collect::<Vec<_>>();
        let sign = *signs.choose(&mut rng).or_internal("普通直播素材无可用演出")?;
        let magnitude = rng.gen_range(10_000..=50_000);
        (sign, if rng.gen_bool(0.5) { magnitude } else { -magnitude })
    };
    effects.find_by_i64("Key", sign).or_internal("原包缺少此直播素材效果")?;
    Ok(
        json!({"instId": inst_id, "materialId": id, "materialType": 0,
        "normalEffect": {"sign": sign, "addon": addon}}),
    )
}

fn materials_from_report(
    pkg:&Package, data: Record<'_>,
    stage_id: &str,
    battle_id: &str,
    report: &Value,
) -> RuleResult<Vec<Value>> {
    let extra = report.pointer("/battleData/stats/extraBattleInfo");
    let extra = some_or!(extra.filter(|value| !value.is_null()), return Ok(Vec::new()));
    let extra = extra.as_object().or_bad_request("extraBattleInfo 必须为对象")?;
    let specials = entries(data, "SpMatDict");
    let mut logs = extra
        .iter()
        .filter(|(key, _)| key.ends_with(",MATERIAL"))
        .collect::<Vec<_>>();
    logs.sort_by(|a, b| a.0.cmp(b.0));
    let mut materials = Vec::new();
    for (key, count) in logs {
        let fields = key.split(',').collect::<Vec<_>>();
        RuleError::reject_if(fields.len() != 3 || fields[0].is_empty() || fields[1].is_empty(), "未知的直播素材日志格式")?;
        let count = count
            .as_u64().filter(|count| *count <= MAX_MATERIALS as u64).or_bad_request("非法直播素材计数")?
            as usize;
        RuleError::reject_if(materials.len().saturating_add(count) > MAX_MATERIALS, "直播素材过多")?;
        for _ in 0..count {
            let inst_id = materials.len() as i64 + 1;
            let material = if fields[1] == "normal_event" {
                normal_material(pkg, data, stage_id, battle_id, inst_id)?
            } else {
                let (id, _) = specials
                    .iter()
                    .find(|(_, item)| {
                        item.str("StageId") == Some(stage_id)
                            && item.str("SpLiveEveId") == Some(fields[1])
                    }).or_bad_request("直播素材事件不属于本关卡")?;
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
    stage_id: &str,
    battle_id: &str,
    report: &Value,
    complete_state: i64,
) -> RuleResult<(Value, i64)> {
    let data = data(pkg)?;
    let constants = constant(data)?;
    let materials = if rank_passed(complete_state) {
        materials_from_report(pkg, data, stage_id, battle_id, report)?
    } else {
        Vec::new()
    };
    let study = constants.require_str("StudyStageId")?;
    let minimum = constants.require_i64("LiveMatAmtLowerLimit")?;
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
    // 主播 U 客户端将 PASS 和 COMPLETE 都视为完成拍摄教学。
    let training = stage_id == study && rank_passed(complete_state)
        && !rank_passed(state.get_i64_or_zero(&[USER[0], USER[1], "stages", stage_id, "state"]));
    let complete_state = if stage_id == study && complete_state == dtnext_rules_core::stage::PASS_STATE {
        3
    } else {
        complete_state
    };
    Ok((
        if training {
            json!({"liveId":live_id,"materials":materials,"pushMessage":[{
                "path":"act4funPassTrainingStage","payload":{}
            }]})
        } else {
            json!({"liveId":live_id,"materials":materials})
        },
        complete_state,
    ))
}

fn effect(data: Record<'_>, effect_id: &str) -> RuleResult<[i64; 3]> {
    let effect = dict(data, "ValueEffectInfoDict", effect_id)
        .ok_or_else(|| RuleError::internal(format!("未知直播效果: {effect_id}")))?;
    let mut result = [0; 3];
    if let Some(params) = effect.list("EffectParams") {
        for index in 0..params.len() {
            let entry = params.table(index).or_internal("无效直播效果表")?;
            if let Some(index) = VALUE_IDS
                .iter()
                .position(|id| entry.str("Key") == Some(*id))
            {
                result[index] = entry.i64("Value").or_internal("直播效果缺少数值")?;
            }
        }
    }
    Ok(result)
}

fn material_effect(data: Record<'_>, material: &Value) -> RuleResult<[i64; 3]> {
    let id = text(material, "materialId")?;
    if integer(material, "materialType")? == 1 {
        let info =
            dict(data, "SpMatDict", id).or_internal("特殊素材配置缺失")?;
        return effect(data, info.require_str("ValueEffectId")?);
    }
    let info =
        dict(data, "NormalMatDict", id).or_internal("普通素材配置缺失")?;
    let normal = material.get("normalEffect").or_internal("普通素材效果缺失")?;
    let sign = match normal.field_i64("sign") {
        Some(sign @ (0 | 1)) => sign,
        _ => return Err(RuleError::internal("普通素材属性无效")),
    };
    let effects = info.list("EffectInfos").or_internal("普通素材属性表缺失")?;
    let effect = effects.find_by_i64("Key", sign)
        .and_then(|item| item.table("Value")).or_internal("普通素材效果映射缺失")?;
    let index = VALUE_IDS
        .iter().position(|id| effect.str("ValueId") == Some(*id)).or_internal("未知直播属性")?;
    let mut result = [0; 3];
    result[index] = integer(normal, "addon")?;
    Ok(result)
}

fn apply_effect(values: &mut [i64; 3], delta: [i64; 3]) -> RuleResult {
    for index in 0..3 {
        values[index] = values[index].checked_add(delta[index]).or_bad_request("直播属性溢出")?;
    }
    Ok(())
}

fn break_ending(data: Record<'_>, values: [i64; 3], limit: i64) -> RuleResult<Option<String>> {
    // 固定顺序，避免 Lua pairs 和 HashMap 的遍历顺序影响结果。
    for (index, id) in VALUE_IDS.iter().enumerate() {
        let field = if values[index] >= limit {
            "HighEndingId"
        } else if values[index] <= -limit {
            "LowEndingId"
        } else {
            continue;
        };
        let info = dict(data, "LiveValueInfoDict", id).or_internal("直播属性配置缺失")?;
        let ending = info.str(field).filter(|s| !s.is_empty()).or_internal("直播结局配置缺失")?;
        return Ok(Some(ending.to_string()));
    }
    Ok(None)
}

fn fan_delta(pkg: &Package, live_id: &str, ending: &str) -> RuleResult<i64> {
    let mut seed = crate::random::fnv1a(&[b"act4fun.fans", live_id.as_bytes(), ending.as_bytes()]);
    if let Some(weights) = mode_pool(pkg, "act4fun.fans", ending) {
        return match draw_mode(weights, &mut StdRng::seed_from_u64(seed)) {
            Some(("gain", count)) => Ok(count),
            Some(("loss", count)) => Ok(-count),
            None => Ok(0),
            _ => Err(RuleError::internal("直播结局粉丝分布配置无效")),
        };
    }
    RuleError::reject_if(!allow_estimates(pkg), "本结局缺少逐场粉丝变化数据，未结算直播")?;
    // 国服存档七个结局各一次、累计 2458 人。无逐场记录时，将样本中的每名粉丝
    // 等概率归于七场中的一场，取本场的分配数。没有证据表明粉丝观感等于人数。
    let gained = (0..2458).filter(|_| crate::random::uniform(&mut seed, 7) == 0).count();
    Ok(gained as i64)
}

fn live_settle(state: &mut PlayerState, pkg: &Package, args: &Value) -> RuleResult<Value> {
    let data = data(pkg)?;
    let live_id = text(args, "liveId")?;
    let process = args.field_array("process").or_bad_request("process 必须为数组")?;
    // 客户端遇到连接异常会重发同一场直播的结算请求。
    if let Some(last) = state.get(&LAST_SETTLED).filter(|last| {
        last.field_str("liveId") == Some(live_id)
            && last.field_array("process") == Some(process)
    }) {
        return Ok(json!({"ending": text(&last, "ending")?}));
    }
    let pending = state.get(&PENDING).or_bad_request("没有待结算的直播")?;
    RuleError::reject_if(pending.field_str("liveId") != Some(live_id), "直播凭证不匹配")?;
    let stage = text(&pending, "stageId")?;
    let materials = pending.field_array("materials").or_internal("直播素材状态损坏")?;
    let constants = constant(data)?;
    let max_turn = constants
        .i64("LiveTurnUpperLimit").filter(|value| *value > 0).or_internal("直播回合上限无效")? as usize;
    let limit = constants
        .i64("LiveValueAbsLimit").filter(|value| *value > 0).or_internal("直播属性上限无效")?;
    if process.is_empty() || process.len() > max_turn || process.len() > materials.len() {
        return Err(RuleError::bad_request("直播回合数无效"));
    }
    let material_map = materials
        .iter()
        .map(|m| Ok((integer(m, "instId")?, m)))
        .collect::<RuleResult<BTreeMap<_, _>>>()?;
    let mut values = [0; 3];
    let mut used = BTreeSet::new();
    let mut used_rolled = BTreeSet::new();
    let mut rolled_draws = 0;
    let rolled_count = entries(data, "SuperChatInfoDict")
        .iter()
        .filter(|(_, info)| info.enum_name("ChatType", CHAT_TYPE) == Some("ROLLED"))
        .count();
    let mut ending = None;
    for turn in process {
        RuleError::reject_if(ending.is_some(), "直播结束后仍有回合")?;
        let inst = integer(turn, "instId")?;
        RuleError::reject_if(!used.insert(inst), "直播素材重复使用")?;
        let material = material_map.get(&inst).or_bad_request("直播素材不属于本场")?;
        let material_id = text(material, "materialId")?;
        let related = dict(data, "SpMatDict", material_id)
            .and_then(|mat| mat.str("AccordingSuperChatId"))
            .filter(|id| !id.is_empty());
        // 客户端先取关联 SC，否则抽取一条普通 SC。未点击的普通 SC 也离开抽取池。
        if related.is_none() {
            rolled_draws += 1;
        }
        apply_effect(&mut values, material_effect(data, material)?)?;
        ending = break_ending(data, values, limit)?;
        if let Some(sc) = turn.get("sc").filter(|v| !v.is_null()) {
            let sc = sc.as_str().filter(|id| !id.is_empty()).or_bad_request("sc 必须为非空字符串")?;
            let info = dict(data, "SuperChatInfoDict", sc).or_bad_request("未知 SuperChat")?;
            let chat_type = info.enum_name("ChatType", CHAT_TYPE);
            let valid = match related {
                Some(id) => chat_type == Some("RELATED") && sc == id,
                None => chat_type == Some("ROLLED") && rolled_draws <= rolled_count && used_rolled.insert(sc),
            };
            RuleError::reject_if(!valid, "SuperChat 与素材不匹配")?;
            // Lua 先判照片是否越界，再决定是否执行已点选的 SC。
            if ending.is_none() {
                apply_effect(
                    &mut values,
                    effect(data, info.require_str("ValueEffectId")?)?,
                )?;
                ending = break_ending(data, values, limit)?;
            }
        }
    }
    let mut good_endings = Vec::new();
    for (id, info) in entries(data, "EndingDict") {
        if info.require_bool("IsGoodEnding")? {
            good_endings.push(id);
        }
    }
    let ending = match ending {
        Some(ending) => ending,
        None if process.len() == max_turn => good_endings.first().cloned().or_internal("缺少正常直播结局")?,
        // 3–7 张照片全部用完且无属性越界时，客户端直接下播。
        None if process.len() == materials.len() => {
            return Err(RuleError::bad_request("素材耗尽时直播未完播"));
        }
        None => return Err(RuleError::bad_request("直播未达到结束条件")),
    };
    dict(data, "EndingDict", &ending).or_internal("未知直播结局")?;
    let first_good = good_endings.contains(&ending)
        && !good_endings.iter().any(|id| {
            state.get_i64_or_zero(&[USER[0], USER[1], "liveEndings", id]) > 0
        });
    let posts = state
        .get_i64_or_zero(&[USER[0], USER[1], "posts"]).checked_add(1).or_bad_request("直播次数溢出")?;
    let times_path = [USER[0], USER[1], "stages", stage, "liveTimes"];
    let times = state.get_i64_or_zero(&times_path).checked_add(1).or_bad_request("关卡直播次数溢出")?;
    let ending_path = [USER[0], USER[1], "liveEndings", &ending];
    let ending_times = state
        .get_i64_or_zero(&ending_path).checked_add(1).or_bad_request("直播结局次数溢出")?;
    let fans_path = [USER[0], USER[1], "fans"];
    let fans = state.get_i64_or_zero(&fans_path)
        .saturating_add(fan_delta(pkg, live_id, &ending)?)
        .clamp(0, i64::from(i32::MAX));
    state.set_i64(&times_path, times)?;
    state.set_i64(&[USER[0], USER[1], "posts"], posts)?;
    state.set_i64(&fans_path, fans)?;
    state.set_i64(&ending_path, ending_times)?;
    state.remove_value(&PENDING)?;
    state.set_value(
        &LAST_SETTLED,
        json!({"liveId": live_id, "process": process, "ending": ending}),
    )?;
    let camera = [USER[0], USER[1], "cameraLv"];
    let previous_level = state.get_i64_or_zero(&camera);
    refresh_camera(state, data)?;
    refresh_missions(state, data)?;
    let mut push = Vec::new();
    let level = state.get_i64_or_zero(&camera);
    if level > previous_level {
        push.push(json!({"path":"act4funCameraLvUpdate","payload":{}}));
    }
    if first_good {
        push.push(json!({"path":"act4funGoodEndingForTheFirstTime","payload":{}}));
    }
    Ok(if push.is_empty() {
        json!({"ending":ending})
    } else {
        json!({"ending":ending,"pushMessage":push})
    })
}

fn recv_mission(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<Value> {
    let data = data(pkg)?;
    refresh_missions(state, data)?;
    let mut collected = Vec::new();
    let mut rewards = Vec::new();
    // 官方请求是 {}，一次领取所有已完成未领取任务。
    for (id, mission) in entries(data, "MissionDatas") {
        let progress = state
            .get(&[USER[0], USER[1], "missions", &id])
            .unwrap_or(Value::Null);
        if progress.field_bool("finished") != Some(true)
            || progress.field_bool("hasRecv") == Some(true)
        {
            continue;
        }
        let list = mission.list("Rewards").or_internal("主播 U 任务缺少奖励表")?;
        rewards.extend(RewardBundle::from_list(pkg, list)?);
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
) -> RuleResult<Value> {
    match action {
        "liveSettle" => live_settle(state, pkg, args),
        "recvMission" => recv_mission(state, pkg, now),
        _ => Err(RuleError::bad_request("未知主播 U 请求")),
    }
}
