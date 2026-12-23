use super::*;
use dtnext_rules_core::random::{fnv1a_add, mix64};

fn slot(
    s: &mut PlayerState,
    d: Record<'_>,
    t: &str,
    board: &Value,
    index: usize,
    ty: &str,
) -> RuleResult<Value> {
    let class = match ty {
        "A" => 3,
        "B" => 2,
        "C" => 1,
        _ => return Err(RuleError::internal("委托等级错误")),
    };
    let pool: Vec<_> = d
        .records("MonthMission")
        .filter(|r| r.i64("TaskClass") == Some(class))
        .filter(|r| {
            !board["list"]
                .array_items()
                .any(|slot| slot["mission"]["id"].as_str() == r.str("Id"))
        })
        .filter_map(|r| {
            r.i64("InnerClassWeight")
                .filter(|w| *w > 0)
                .map(|w| (r, w as u64))
        })
        .collect();
    let sum = pool.iter().map(|(_, w)| *w).sum::<u64>();
    RuleError::internal_if(sum == 0, "委托候选池为空")?;
    let uid = s.get(&["status", "uid"]).or_internal("缺少玩家标识")?;
    let mut h = 0xcbf29ce484222325;
    fnv1a_add(
        &mut h,
        &serde_json::to_vec(&(&uid, t, &board["updateId"], index, &board["refresh"]))?,
    );
    let mut roll = mix64(h) % sum;
    for (row, w) in pool {
        if roll >= w {
            roll -= w;
            continue;
        }
        let target = strings(row.list("ParamList"))
            .next()
            .and_then(|s| s.parse::<i64>().ok())
            .or_internal("委托缺少目标")?;
        return Ok(
            json!({"type":ty,"mission":{"type":ty,"tmpl":row.str("Template"),"id":row.str("Id"),"state":0,"target":target,"value":0}}),
        );
    }
    Err(RuleError::internal("月度委托抽取失败"))
}
pub(super) fn publish(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    t: &str,
    d: Record<'_>,
) -> RuleResult {
    let current = d.records("Updates").find(|row| {
        row.i64_or_zero("TopicUpdateTime") <= now && row.i64_or_zero("TopicEndTime") > now
    });
    let Some(id) = current.and_then(|row| row.nonempty_str("UpdateId")) else {
        return Ok(());
    };
    if s.get_str(&["rlv2", "outer", t, "mission", "updateId"])
        .as_deref()
        == Some(id)
    {
        return Ok(());
    }
    let count = root(p)?
        .table("Constant")
        .and_then(|r| r.i64("MonthlyTaskManualRefreshLimit"))
        .or_internal("缺少每月委托刷新次数")?;
    let mut board = json!({"updateId":id,"refresh":count,"list":[]});
    for (index, ty) in ["A", "B", "C", "C"].into_iter().enumerate() {
        let item = slot(s, d, t, &board, index, ty)?;
        board["list"].as_array_mut().unwrap().push(item);
    }
    s.set_value(&["rlv2", "outer", t, "mission"], board)?;
    Ok(())
}
pub fn refresh_month_mission(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    t: &str,
    index: i64,
) -> RuleResult<bool> {
    let d = detail(p, t)?;
    publish(s, p, now, t, d)?;
    let path = ["rlv2", "outer", t, "mission"];
    let mut board = s.get(&path).or_bad_request("缺少月度委托")?;
    RuleError::reject_if(
        !d.records("Updates").any(|row| {
            row.str("UpdateId") == board["updateId"].as_str()
                && row.i64_or_zero("TopicUpdateTime") <= now
                && row.i64_or_zero("TopicEndTime") > now
        }),
        "本期月度委托已结束",
    )?;
    let i = index as usize;
    let item = &board["list"][i];
    let ty = item["type"].as_str().or_bad_request("委托槽位不存在")?;
    let left = board["refresh"].i64_or_zero();
    RuleError::reject_if(left <= 0 || item["mission"]["state"] != 0, "委托不可刷新")?;
    let next = slot(s, d, t, &board, i, ty)?;
    board["list"][i] = next;
    board["refresh"] = json!(left - 1);
    Ok(s.set_value(&path, board)?)
}
fn delta(row: Record<'_>, run: &Value, brief: &Value, record: &Value) -> i64 {
    let params: Vec<_> = strings(row.list("ParamList")).skip(1).collect();
    let key = params.first().copied().unwrap_or_default();
    let facts = &run["facts"];
    let count = |field: &str| record[field].i64_or_zero();
    let sum = |v: &Value| {
        params
            .iter()
            .map(|&name| v[name].i64_or_zero())
            .sum::<i64>()
    };
    match row.str("Template").unwrap_or_default() {
        "GainItem" => record[match key {
            "CAPSULE" => "capsuleList",
            "ACTIVE_TOOL" => "activeToolList",
            _ => "relicList",
        }]
        .array_items()
        .len() as i64,
        "CerternItem" => record["relicList"]
            .array_items()
            .filter(|item| item.as_str() == Some(key))
            .count() as i64,
        "GainCharacter" => count("cntRecruitChar"),
        "AccelerateCharacter" => count("cntUpgradeChar"),
        "AccelerateLevel" => brief["level"].i64_or_zero() - 1,
        "KillEnemy" => count("cntKillEnemy"),
        "PassNode" => count("cntArrivedNode"),
        "PassNodeType" => sum(&record["cntArrivedNodeType"]),
        "PassNodeSkyType" => sum(&facts["skyNodes"]),
        "PassFloor" => run["passedZones"].array_items().len() as i64,
        "PassFloorDuringVariation" => record["zones"]
            .array_items()
            .filter(|z| {
                z["variation"].array_items().len() > 0
                    && run["passedZones"].array_items().any(|v| v == &z["zoneId"])
            })
            .count() as i64,
        "PassEnding" => brief["success"].i64_or_zero(),
        "PerfectBattle" => count("cntPerfectBattle"),
        "ProtectBox" => count("cntProtectBox"),
        "BuyItemInStore" => count("cntShopBuy"),
        "UsePopulation" => brief["endProperty"]["populationCost"].i64_or_zero(),
        "FreeGainCharacter" => count("cntRecruitFree"),
        "HelpfulGainCharacter" => count("cntRecruitAssist"),
        "GainCerternProfession" => sum(&record["cntRecruitProfession"]),
        "KillBoss" | "KillCerternEnemy" => sum(&facts["kills"]),
        "PassBattleStage" => sum(&facts["stages"]),
        "UseItem" => sum(&facts["used"]),
        "CandleCharacter" => facts["candleTimes"].i64_or_zero(),
        "UseGold" => facts["goldSpent"].i64_or_zero(),
        "SaveGold" => facts["bankPut"].i64_or_zero(),
        "SoldItemInStore" => sum(&facts["recycles"]),
        "UseTotem" => run["record"]["totemUses"].i64_or_zero(),
        "UseAlchemy" => count("alchemy"),
        name => run[match name {
            "CopperDraw" => "copperDraws",
            "MoveByScrap" => "scrapMoves",
            "CompleteNodeMission" => "nodeMissions",
            "TempUpgrade" => "tempUpgrade",
            "OpenRoad" => "openRoad",
            "LoseChaosBuff" => "loseChaos",
            "GrowSeed" => "growSeed",
            "CntBattlePawn" => "battlePawn",
            _ => return 0,
        }]
        .i64_or_zero(),
    }
}
pub(in super::super) fn settle_missions(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    run: &Value,
    brief: &Value,
    record: &Value,
) -> RuleResult<i64> {
    let t = brief["theme"].str_or_empty();
    let d = detail(p, t)?;
    let diff = difficulty(
        d,
        brief["mode"].str_or_empty(),
        brief["modeGrade"].i64_or_zero(),
    )?;
    if diff.bool("DoMonthTask") != Some(true) {
        return Ok(0);
    }
    publish(s, p, now, t, d)?;
    let path = ["rlv2", "outer", t, "mission"];
    let mut board = s.get(&path).unwrap_or_default();
    if !d.records("Updates").any(|r| {
        r.str("UpdateId") == board["updateId"].as_str()
            && r.i64_or_zero("TopicUpdateTime") <= now
            && now < r.i64_or_zero("TopicEndTime")
    }) {
        return Ok(0);
    }
    let mut bp = 0;
    for slot in board["list"].as_array_mut().into_iter().flatten() {
        let m = &mut slot["mission"];
        if m["state"] != 0 {
            continue;
        }
        let row = d
            .records("MonthMission")
            .find(|r| r.str("Id") == m["id"].as_str())
            .or_internal("未找到月度委托配置")?;
        let add = delta(row, run, brief, record);
        if add <= 0 {
            continue;
        }
        m["value"] = json!(m["value"].i64_or_zero() + add);
        if m["value"].i64_or_zero() >= m["target"].i64_or_zero() {
            m["state"] = json!(1);
            bp += row.i64_or_zero("TokenRewardNum");
        }
    }
    s.set_value(&path, board)?;
    Ok(bp)
}
