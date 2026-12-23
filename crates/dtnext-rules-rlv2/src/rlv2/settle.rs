use super::{event, lifecycle, outer};
use crate::{Context, Settlement};
use base64::{engine::general_purpose::STANDARD, Engine};
use dtnext_data::record::{key_values, strings};
use dtnext_rules_core::{ext::*, prelude::*};
use flate2::{write::ZlibEncoder, Compression};
use std::io::Write;

mod modes;
mod progress;
pub(super) use modes::start_mission;

pub(super) fn refresh_inner(s: &mut PlayerState, p: &Package) -> RuleResult {
    let Some(mode) = s
        .get_str(&["rlv2", "current", "game", "mode"])
        .filter(|m| matches!(m.as_str(), "CHALLENGE" | "MONTH_TEAM"))
    else {
        return Ok(());
    };
    let game = s
        .get(&["rlv2", "current", "game"])
        .or_internal("缺少模式信息")?;
    let run = ext_get(s, &["rlv2", "run"]).or_internal("缺少任务统计")?;
    let prop = s
        .get(&["rlv2", "current", "player", "property"])
        .or_internal("缺少指挥属性")?;
    let mut brief = json!({"theme":game["theme"],"mode":mode,"predefined":game["predefined"],"success":0,"level":prop["level"],
        "endProperty":{"populationMax":prop["population"]["max"],"vision":s.get_i64_or_zero(&["rlv2","current","module","vision","value"])}});
    let mut record = run["record"].clone();
    record["cntZone"] = json!(record["zones"].array_items().len());
    modes::finish_mission(s, p, &mut brief, &record, &run)?;
    let mut tasks = run["innerMission"].as_array().cloned().unwrap_or_default();
    if mode == "MONTH_TEAM" {
        tasks.push(json!({"id":game["predefined"]}));
    }
    for (index, item) in tasks.iter_mut().enumerate() {
        item["progress"] = brief[if index == 0 {
            "innerMissionProcess"
        } else {
            "innerMissionProcessAddition"
        }]
        .clone();
    }
    s.set_value(
        &["rlv2", "current", "player", "innerMission"],
        Value::Array(tasks),
    )?;
    Ok(())
}

pub fn growth_wire_min(_t: &str, entry: &Value) -> i64 {
    entry["buff"]["pointCost"].i64_or_zero()
}
pub fn growth_balance_cap(p: &Package, t: &str, entry: &Value, now: i64) -> RuleResult<i64> {
    let d = outer::detail(p, t)?;
    let total = d
        .table("DetailConst")
        .and_then(|r| r.i64("OuterBuffTokenSum"))
        .or_internal("缺少天赋总成本")?;
    let tree = outer::developments(p, t)?;
    let open = key_values(tree.list("Developments"))
        .filter(|(_, r)| outer::enroll(d, *r, now))
        .map(|(_, r)| r.i64_or_zero("TokenCost"))
        .sum::<i64>();
    Ok(total.min(open).max(growth_wire_min(t, entry)))
}

fn score(
    p: &Package,
    t: &str,
    brief: &Value,
    record: &Value,
    run: &Value,
    outer: &Value,
    now: i64,
) -> RuleResult<Value> {
    let d = outer::detail(p, t)?;
    let grade = brief["modeGrade"].i64_or_zero();
    let row = outer::difficulty(d, brief["mode"].str_or_empty(), grade)?;
    let factor = row
        .f64("ScoreFactor")
        .or_else(|| row.f32("ScoreFactor").map(f64::from))
        .or_else(|| {
            matches!(brief["mode"].as_str(), Some("MONTH_TEAM" | "CHALLENGE")).then_some(0.)
        })
        .or_internal("缺少难度计分倍率")?;
    let percent = (factor * 100.).round() as i64;
    let tree = outer::developments(p, t)?;
    let mut conversion = 100;
    for (id, r) in key_values(tree.list("Developments")) {
        if outer["buff"]["unlocked"][id].i64_or_zero() == 0 {
            continue;
        }
        for effect in r
            .records("BuffDisplayInfo")
            .filter(|r| r.str("DisplayType") == Some("display_grow_point"))
        {
            conversion += effect.i64_or_zero("DisplayNum");
        }
        if matches!(t, "rogue_4" | "rogue_5" | "rogue_6")
            && tree
                .dict_record("DevelopmentsDifficultyNodeInfos", id)
                .and_then(|info| info.i64("EnableGrade"))
                .is_some_and(|g| grade >= g)
        {
            conversion += 2;
        }
    }
    let black = t == "rogue_6";
    let scores = [0, if black { 40 } else { 30 }, 80, 150, 270, 400, 550, 650];
    let zones = run["passedZones"]
        .array_items()
        .len()
        .min(if black || t == "rogue_1" { 6 } else { 7 });
    let item_count = |list: &str| record[list].array_items().len() as i64;
    let items = item_count("relicList")
        + item_count("activeToolList")
        + item_count("capsuleList")
        + if black {
            item_count("scrapList") - run["initialRelics"].i64_or_zero()
        } else {
            -run["predefinedRelics"].i64_or_zero()
        };
    let n = |k: &str| record[k].i64_or_zero();
    let recruits = n("cntRecruitChar") + n("cntUpgradeChar") - run["initialRecruits"].i64_or_zero();
    let mut rows = vec![[zones as i64, scores[zones]]];
    for (count, weight) in [
        (n("cntArrivedNode"), 1),
        (n("cntBattleNormal"), 10),
        (n("cntBattleElite"), 20),
        (n("cntBattleBoss"), 30),
        (items.max(0), 5),
        (recruits.max(0), 2),
    ] {
        rows.push([count, count * weight]);
    }
    let score = rows.iter().map(|r| r[1]).sum::<i64>() * percent / 100;
    let bp = score * conversion / 100;
    let point = outer["bp"]["point"].i64_or_zero();
    let cap = outer::sample_cap(p, t, now).or_internal("缺少本期里程碑配置")?;
    let owned = outer["buff"]["pointOwned"].i64_or_zero();
    let limit = growth_balance_cap(p, t, outer, now)?;
    let (rate, earned) = if t == "rogue_1" {
        (
            outer::root(p)?.table("Constant").and_then(|c| {
                c.f32("OuterBuffTokenRatio")
                    .map(|r| r as i64)
                    .or_else(|| c.i64("OuterBuffTokenRatio"))
            }),
            bp,
        )
    } else {
        (
            d.table("GameConst").and_then(|c| c.i64("GpScoreRatio")),
            score,
        )
    };
    let rate = rate
        .filter(|r| *r > 0)
        .or_internal("缺少成长点数折算比例")?;
    let before = outer["buff"]["score"].i64_or_zero().max(owned * rate);
    let after = (before + earned).min(limit * rate).max(before);
    let gp = (after / rate - before / rate).min((limit - owned).max(0));
    Ok(
        json!({"detail":rows,"scoreFactor":percent as f64/100.,"score":score,"buff":conversion as f64/100.,
        "bp":{"cnt":bp,"from":point,"to":point+(cap-point).max(0).min(bp)},"gp":gp,"gpChange":[owned,owned+gp],"accumulation":[before,after]}),
    )
}
fn summarize(s: &mut PlayerState, run: &Value) -> Value {
    let mut r = run["record"].clone();
    if let Some(data) = r.as_object_mut() {
        data.retain(|k, _| {
            k.starts_with("cnt")
                || k.ends_with("List")
                || matches!(
                    k.as_str(),
                    "zones" | "nodeMission" | "squadBuff" | "charBuff"
                )
        });
    }
    for key in [
        "cntBattleNormal",
        "cntBattleElite",
        "cntBattleBoss",
        "cntArrivedNode",
        "cntRecruitChar",
        "cntUpgradeChar",
        "cntKillEnemy",
        "cntShopBuy",
        "cntPerfectBattle",
        "cntProtectBox",
        "cntRecruitFree",
        "cntRecruitAssist",
        "cntRecruitNpc",
    ] {
        if r[key].is_null() {
            r[key] = json!(0);
        }
    }
    for key in ["relicList", "activeToolList", "capsuleList", "zones"] {
        if r[key].is_null() {
            r[key] = json!([]);
        }
    }
    for key in ["cntRecruitProfession", "cntArrivedNodeType", "nodeMission"] {
        if r[key].is_null() {
            r[key] = json!({});
        }
    }
    r["cntZone"] = json!(r["zones"].array_items().len());
    let chars = s
        .get(&["rlv2", "current", "troop", "chars"])
        .unwrap_or_default();
    let mut troop: Vec<_> = chars.object_entries().collect();
    troop.sort_by_key(|(id, _)| id.parse::<u64>().ok());
    let mut buffs = Vec::new();
    let mut units = Vec::new();
    for (id, unit) in troop {
        let mut summary = json!({"instId":id});
        for key in [
            "charId",
            "type",
            "upgradePhase",
            "evolvePhase",
            "level",
            "currentTmpl",
        ] {
            if !unit[key].is_null() {
                summary[key] = unit[key].clone();
            }
        }
        buffs.extend(unit["charBuff"].array_items().cloned());
        units.push(summary);
    }
    r["troopChars"] = Value::Array(units);
    r["charBuff"] = Value::Array(buffs);
    r["squadBuff"] = s
        .get(&["rlv2", "current", "buff", "squadBuff"])
        .unwrap_or_else(|| json!([]));
    r
}
fn encode_detail(
    s: &mut PlayerState,
    brief: &Value,
    record: &Value,
    run: &Value,
    module: &Value,
) -> RuleResult<String> {
    let mut data = json!({"brief":brief,"troopChars":record["troopChars"]});
    if brief["theme"] == "rogue_2" {
        data["san"] = module["san"]["sanity"].clone();
        data["dice"] = module["dice"].clone();
        data["mutation"] = record["charBuff"].clone();
        data["virtue"] = record["squadBuff"].clone();
        data["special"] = record["nodeMission"].clone();
    } else {
        let mut zones = record["zones"].clone();
        let trace = s
            .get(&["rlv2", "current", "player", "trace"])
            .unwrap_or_default();
        for z in zones.as_array_mut().into_iter().flatten() {
            let index = z["index"].to_string();
            let mut steps = vec![];
            for v in trace.array_items().filter(|v| v["zone"] == z["index"]) {
                let pos = &v["position"];
                let id = (pos["x"].i64_or_zero() * 100 + pos["y"].i64_or_zero()).to_string();
                let node = &run["nodes"][&index][&id];
                steps.push(
                    json!({"index":id,"position":pos,"type":node["type"],"pass":node["pass"]}),
                );
            }
            z["pass"] = json!(run["passedZones"]
                .array_items()
                .any(|id| id == &z["zoneId"]));
            z["steps"] = Value::Array(steps);
        }
        data["zones"] = zones;
        data["initial"] = json!({"mode":brief["mode"],"band":brief["band"],"recruitSet":run["recruitSet"],"relics":run["startingRelics"],"recruits":run["startingRecruits"]});
    }
    let mut stream = ZlibEncoder::new(Vec::new(), Compression::default());
    stream
        .write_all(&serde_json::to_vec(&data)?)
        .map_err(|e| RuleError::internal(e.to_string()))?;
    Ok(STANDARD.encode(
        stream
            .finish()
            .map_err(|e| RuleError::internal(e.to_string()))?,
    ))
}

pub(super) fn freeze(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    success: bool,
    ending: Option<&str>,
    cause: &str,
) -> RuleResult<Value> {
    let game = s
        .get(&["rlv2", "current", "game"])
        .or_internal("缺少单局配置")?;
    let t = game.field_str("theme").or_internal("主题缺失")?;
    let run = ext_get(s, &["rlv2", "run"]).or_internal("缺少单局事实")?;
    RuleError::reject_if(!run["terminalScore"].is_null(), "终局已冻结")?;
    let property = s
        .get(&["rlv2", "current", "player", "property"])
        .or_internal("缺少终局属性")?;
    let module = s.get(&["rlv2", "current", "module"]).unwrap_or_default();
    let mut end_property = json!({"hp":property["hp"]["current"],"gold":property["gold"],"populationCost":property["population"]["cost"],"populationMax":property["population"]["max"]});
    for (key, field) in [
        ("san", "sanity"),
        ("vision", "value"),
        ("chaos", "chaosList"),
        ("disaster", "curDisasterId"),
        ("wrath", "value"),
    ] {
        if !module[key][field].is_null() {
            end_property[key] = module[key][field].clone()
        }
    }
    let record = summarize(s, &run);
    let cursor = s.get_i64_or_zero(&["rlv2", "current", "player", "cursor", "zone"]);
    let zone = record["zones"]
        .array_items()
        .find(|z| z["index"] == cursor)
        .and_then(|z| z.field_str("zoneId"))
        .unwrap_or_default();
    let mut brief = json!({"level":property["level"],"over":true,"success":i64::from(success),"ending":ending.unwrap_or_default(),
        "theme":t,"mode":game["mode"],"predefined":game["predefined"],"band":run["band"],"startTs":game["start"],"endTs":now,
        "endZoneId":zone,"endProperty":end_property,"innerMission":false,"innerMissionProcess":null,"modeGrade":game["modeGrade"]});
    if !matches!(t, "rogue_1" | "rogue_2") {
        brief["innerMissionProcessAddition"] = Value::Null;
    }
    if let Some(seed) = run.field_str("seed") {
        brief["seed"] = json!(seed);
    }
    modes::finish_mission(s, p, &mut brief, &record, &run)?;
    let outer = s
        .get(&["rlv2", "outer", t])
        .or_internal("缺少主题局外记录")?;
    let score = score(p, t, &brief, &record, &run, &outer, now)?;
    let detail = encode_detail(s, &brief, &record, &run, &module)?;
    ext_set(s, &["rlv2", "run", "terminalScore"], score)?;
    ext_set(s, &["rlv2", "run", "terminalCause"], json!(cause))?;
    s.set_value(&["rlv2", "current", "record", "brief"], &brief)?;
    Ok(
        json!({"success":i64::from(success),"result":{"brief":brief,"record":record},"detailStr":detail,"popReport":false}),
    )
}

pub struct Outcome {
    pub game: Value,
    pub outer: Value,
    pub theme: String,
    pub mission_samples: i64,
    pub relic_samples: i64,
    pub sp_operator_info: Vec<Value>,
}

pub fn game_settle(s: &mut PlayerState, c: &Context<'_>, now: i64) -> RuleResult<Outcome> {
    let (_, content) = event::front(s, event::Kind::GameSettle)?;
    let mut game = content["result"].clone();
    let run = ext_get(s, &["rlv2", "run"]).or_internal("缺少本局结算上下文")?;
    let mut score = run
        .get("terminalScore")
        .filter(|v| v.is_object())
        .or_internal("终局得分尚未冻结")?
        .clone();
    let b = &game["brief"];
    let r = &game["record"];
    let t = b.field_str("theme").or_internal("结算缺少主题")?;
    let mode = b.field_str("mode").or_internal("结算缺少模式")?;
    let grade = b["modeGrade"].i64_or_zero();
    let success = b["success"] == 1;
    let diff = outer::difficulty(outer::detail(c, t)?, mode, grade)?;
    let cap = outer::sample_cap(c, t, now).or_internal("缺少里程碑上限")?;
    let bp_path = ["rlv2", "outer", t, "bp", "point"];
    let before = s.get_i64_or_zero(&bp_path);
    let gained = score["bp"]["cnt"].i64_or_zero();
    let point = before + gained.min((cap - before).max(0));
    score["bp"] = json!({"from":before,"to":point,"cnt":gained});
    let mut buff = s
        .get(&["rlv2", "outer", t, "buff"])
        .or_internal("缺少天赋记录")?;
    let gp = score["gp"].i64_or_zero();
    let start = buff["pointOwned"].i64_or_zero();
    buff["pointOwned"] = json!(start + gp);
    buff["score"] = score["accumulation"][1].clone();
    score["gpChange"] = json!([start, start + gp]);
    s.set_value(&["rlv2", "outer", t, "buff"], buff)?;
    let mission_samples =
        outer::settle_missions(s, c, now, &run, b, r)? + modes::settle(s, c, now, b)?;
    let relic_samples = progress::update(
        s,
        c,
        now,
        &run,
        b,
        r,
        diff.bool("CanUnlockItem") == Some(true),
    )?;
    s.set_i64(
        &bp_path,
        point + (mission_samples + relic_samples).min((cap - point).max(0)),
    )?;
    let settlement = Settlement {
        theme: t,
        mode,
        record: r,
        success,
        score: score["score"].i64_or_zero(),
    };
    if run["activity"].is_null() || run["activity"]["badge"] == true {
        (c.services.medals)(s, c, now, &settlement)?;
    }
    progress::train(s, &run, b, r)?;
    let sp_operator_info = (c.services.progress)(s, c, now, &settlement)?;
    progress::collection(s, c, now, &run, b, r)?;
    let outer = s
        .get(&["rlv2", "outer", t])
        .or_internal("结算后缺少主题状态")?;
    let theme = t.to_owned();
    game["score"] = score;
    lifecycle::clear(s)?;
    Ok(Outcome {
        game,
        outer,
        theme,
        mission_samples,
        relic_samples,
        sp_operator_info,
    })
}
pub fn build_settle_outer(
    before: &Value,
    after: &Value,
    mission_samples: i64,
    relic_samples: i64,
) -> Value {
    let missions = |o: &Value| {
        o["mission"]["list"]
            .array_items()
            .map(|v| v["mission"].clone())
            .collect::<Vec<_>>()
    };
    let unlocked = |key: &str| {
        after["collect"][key]
            .object_entries()
            .filter(|(id, r)| r["state"] == 2 && before["collect"][key][*id]["state"] != 2)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>()
    };
    let end = after["bp"]["point"].i64_or_zero();
    let start = before["bp"]["point"]
        .i64_or_zero()
        .max(end - mission_samples - relic_samples);
    let middle = (start + mission_samples).min(end);
    let empty = json!({"cnt":0,"from":end,"to":end});
    json!({"mission":{"before":missions(before),"after":missions(after)},
        "missionBp":{"cnt":mission_samples,"from":start,"to":middle},
        "relicBp":{"cnt":relic_samples,"from":middle,"to":end},"totemBp":empty,"fragmentBp":empty,
        "relicUnlock":unlocked("relic"),"totemUnlock":[],"fragmentUnlock":unlocked("fragment"),"gp":0})
}
