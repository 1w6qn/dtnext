use super::{digest, text};
use dtnext_data::resources::sha256;
use serde_json::{Value, json};

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

pub(super) fn practice(plan: &Value) -> Value {
    let mut gaps = vec![
        "缺少内容包、地图和阵容摘要，未绑定完整对局输入及种子",
        "动作 at 是计划秒数，windowTicks 是容许窗口，未记录实际生效帧及帧内顺序",
        "缺少逐帧事件、单位状态、随机结果和实测终局",
    ];
    if !text(&plan["stageId"]) || !text(&plan["levelId"]) || !plan["difficulty"].is_u64() {
        gaps.push("缺少关卡、地图或难度");
    }
    if !text(&plan["resVersion"]) || !text(&plan["clientVersion"]) {
        gaps.push("资源或客户端版本缺失");
    }
    let squad = list(&plan["squad"]);
    if squad.is_empty()
        || squad.iter().any(|unit| {
            !text(&unit["charId"])
                || !unit["instId"].is_u64()
                || ![
                    "level",
                    "phase",
                    "potentialRank",
                    "favorBattlePhase",
                    "skillIndex",
                    "skillLevel",
                    "uniequipLevel",
                ]
                .iter()
                .all(|k| unit[*k].is_i64())
                || (unit["skillIndex"].as_i64().is_some_and(|i| i >= 0) && !text(&unit["skillId"]))
                || (unit["uniequipLevel"].as_u64().is_some_and(|i| i > 0)
                    && !text(&unit["uniequipId"]))
        })
    {
        gaps.push("阵容、练度、技能或模组输入不完整");
    }
    let actions = list(&plan["actions"]);
    if actions.is_empty()
        || actions.iter().any(|action| {
            !action["at"].as_f64().is_some_and(|at| at >= 0.)
                || !text(&action["charId"])
                || !squad.iter().any(|u| u["charId"] == action["charId"])
                || match action["type"].as_str() {
                    Some("deploy") => {
                        !action["row"].is_i64()
                            || !action["col"].is_i64()
                            || !text(&action["direction"])
                    }
                    Some("skill") => false,
                    _ => true,
                }
        })
    {
        gaps.push("动作缺失、未绑定阵容或缺少执行参数");
    }
    json!({"format":"dtnext-practice-v1","status":"insufficient","stage":plan["stageId"],
        "level":plan["levelId"],"client_version":plan["clientVersion"],"version":plan["resVersion"],
        "squad_size":squad.len(),"actions":actions.len(),"window_ticks":plan["windowTicks"],
        "goal":plan["goal"],"gaps":gaps})
}

pub(super) fn archive(bundle: &Value) -> Value {
    let e = &bundle["evidence"];
    let release = &e["release"];
    let recording = &e["recording"];
    let meta = &recording["metadata"];
    let squad = list(&recording["squad"]);
    let actions = list(&bundle["plan"]["actions"]);
    let mut gaps = vec![
        "明文没有逐帧输入摘要、地图摘要、阵容摘要及完整对局上下文",
        "轮询 trace 只反映执行进度，缺少动作生效帧、帧内事件顺序、单位状态和逐次随机结果",
        "结算和录像元数据只能核对汇总，未解析 battleReplay 内容",
    ];
    let hash_matches = bundle["battleReplay"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| sha256(s.as_bytes()) == e["replayHash"] && e["replayHash"] == recording["hash"]);
    if hash_matches != Some(true) {
        gaps.push("录像文本缺失或与明文声明的摘要不一致");
    }
    if !text(&release["clientVersion"])
        || !text(&release["resVersion"])
        || !digest(&release["releaseId"])
        || !digest(&e["package"])
    {
        gaps.push("客户端、资源版本或内容包身份不完整");
    }
    if !text(&meta["levelId"]) || !text(&e["stageId"]) || meta["stageId"] != e["stageId"] {
        gaps.push("地图或关卡缺失，或录像与本局关卡不符");
    }
    if e["slot"] == "preserved" {
        gaps.push("沿用了之前的录像，不能关联本次结算");
    } else if !e["kills"].is_u64() || meta["killedEnemiesCnt"] != e["kills"] {
        gaps.push("录像和结算的击杀数缺失或不一致");
    }
    if !text(&e["outcome"]) || !e["stars"].is_u64() {
        gaps.push("缺少战斗结果或星数");
    }
    if !meta["seed"].is_i64() && !e["seed"].is_i64() {
        gaps.push("明文未列出战斗种子");
    }
    if squad.is_empty() || squad.iter().any(|unit| !text(&unit["charId"])) {
        gaps.push("缺少完整干员标识，无法只凭实例号或皮肤确认阵容");
    }
    if actions.is_empty() {
        gaps.push("没有明文作业");
    } else if bundle["plan"]["stage_name"] != e["stageId"] {
        gaps.push("作业关卡与结算关卡不符");
    }
    json!({"format":"battle-archive","status":"insufficient","stage":e["stageId"],
        "level":meta["levelId"],"client_version":release["clientVersion"],"version":release["resVersion"],
        "release":release["releaseId"],"package":e["package"],"squad_size":squad.len(),
        "actions":actions.len(),"replay_hash_matches":hash_matches,"slot":e["slot"],
        "outcome":e["outcome"],"stars":e["stars"],"kills":e["kills"],"gaps":gaps})
}
