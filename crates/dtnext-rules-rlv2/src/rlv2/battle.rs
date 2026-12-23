use super::{effect, event, lifecycle, map, outer, random, resource, runtime};
use crate::Context;
use dtnext_rules_core::{ext, prelude::*, report};
mod reward;
pub use reward::{choose_battle_reward, finish_battle_reward};

const ACTIVE: &[&str] = &["rlv2", "battle"];
const PROPERTY: &[&str] = &["rlv2", "current", "player", "property"];

pub struct BattleFacts {
    pub complete_state: i64,
    pub kills: i64,
    pub damage: i64,
}
pub struct BattleFinish {
    pub victory: bool,
    pub final_battle: bool,
    pub push_messages: Vec<Value>,
}

pub(super) fn queue(s: &mut PlayerState, stage: &str, source: &str) -> RuleResult {
    let before = event::first_id(s);
    let event_id = event::insert(
        s,
        before.as_deref(),
        event::Kind::Battle,
        json!({"battle":{"state":0}}),
    )?;
    let visit = ext::ext_get(s, &["rlv2", "run", "visit"]);
    if let Some(v) = visit.as_ref().filter(|v| v["node"].is_string()) {
        s.set_value(
            &[
                "rlv2",
                "current",
                "map",
                "zones",
                v["zone"].str_or_empty(),
                "nodes",
                v["node"].str_or_empty(),
                "stage",
            ],
            json!(stage),
        )?;
    }
    ext::ext_set(
        s,
        ACTIVE,
        json!({"event":event_id,"stage":stage,"source":source,"visit":visit}),
    )?;
    Ok(())
}

fn squad_snapshot(s: &mut PlayerState, squad: &Value) -> RuleResult<Vec<Value>> {
    let mut roster = vec![];
    for slot in squad["slots"].array_items().filter(|v| !v.is_null()) {
        let key = slot["charInstId"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| slot["charInstId"].to_string());
        let mut row = s
            .get(&["rlv2", "current", "troop", "chars", &key])
            .or_bad_request("编队干员不在本次探索中")?;
        let template = slot
            .field_str("currentTmpl")
            .or_else(|| row.field_str("currentTmpl"))
            .map(str::to_owned);
        let active = if let Some(id) = template {
            row["currentTmpl"] = json!(id);
            &mut row["tmpl"][id]
        } else {
            &mut row
        };
        if let Some(skill) = slot.get("skillIndex") {
            active["defaultSkillIndex"] = skill.clone();
        }
        if let Some(eq) = slot.get("currentEquip") {
            active["currentEquip"] = eq.clone();
        }
        roster.push(row);
    }
    Ok(roster)
}

fn battle_buffs(s: &mut PlayerState, p: &Package, theme: &str) -> RuleResult<Vec<Value>> {
    let mut out = vec![];
    let unlocked = s
        .get(&["rlv2", "outer", theme, "buff", "unlocked"])
        .unwrap_or_default();
    if unlocked.is_object() {
        let tree = outer::developments(p, theme)?;
        for (id, state) in unlocked.object_entries() {
            if state == false || state == 0 || state.is_null() {
                continue;
            }
            let Some(node) = tree.dict_record("Developments", id) else {
                continue;
            };
            for b in node.records("BuffDisplayInfo") {
                let Some(stat) = b
                    .str("DisplayType")
                    .and_then(|t| t.strip_prefix("display_bat_"))
                else {
                    continue;
                };
                if matches!(stat, "max_hp" | "atk" | "def") {
                    out.push(json!({"key":"char_attribute_mul","blackboard":[{"key":stat,"value":b.i64_or_zero("DisplayNum") as f64/100.0}]}));
                }
            }
        }
    }
    let buffs = ext::ext_get(s, &["rlv2", "run", "battleBuffs"]).unwrap_or_default();
    out.extend(buffs.array_items().cloned());
    super::scene::mission::buffs(s, &mut out);
    Ok(out)
}

fn battle_id(s: &mut PlayerState, event: &str) -> RuleResult<String> {
    let mut bytes = [0u8; 16];
    for b in &mut bytes {
        *b = random::below(s, "battleId", event, 256)? as u8;
    }
    bytes[6] = bytes[6] & 15 | 64;
    bytes[8] = bytes[8] & 63 | 128;
    let hex = format!("{:032x}", u128::from_be_bytes(bytes));
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

fn accept(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    requested: &str,
    squad: &Value,
    provided: Option<&str>,
) -> RuleResult<String> {
    let (event_id, mut content) = event::front(s, event::Kind::Battle)?;
    let mut encounter = ext::ext_get(s, ACTIVE).or_internal("缺少待开战场次")?;
    let stage = encounter
        .field_str("stage")
        .or_internal("场次关卡缺失")?
        .to_owned();
    RuleError::reject_if(
        encounter["event"] != event_id || !requested.is_empty() && stage != requested,
        "关卡与当前待办不符",
    )?;
    if let Some(id) = encounter.field_str("battleId") {
        return Ok(id.to_owned());
    }
    let theme = runtime::theme(s)?;
    let detail = resource::detail(s, p)?;
    let info = detail
        .dict_record("Stages", &stage)
        .or_internal("缺少集成战略关卡")?;
    let config = detail.table("GameConst").or_internal("主题战斗常量缺失")?;
    let id = match provided {
        Some(v) => v.to_owned(),
        None => battle_id(s, &event_id)?,
    };
    let roster = squad_snapshot(s, squad)?;
    let mut boxes = json!({});
    if let Some(chances) = info.list("BoxProb") {
        for (i, field) in ["NormBoxTrapId", "RareBoxTrapId"].iter().enumerate() {
            let Some(prob) = chances.f64(i) else { continue };
            if random::below(s, "battleBox", &format!("{stage}/{i}"), 10000)?
                < (prob * 10000.0).round() as usize
            {
                let trap = config.nonempty_str(field).or_internal("缺少箱子定义")?;
                boxes[trap] = json!(1);
            }
        }
    }
    let mut dice = vec![];
    if theme == "rogue_2" {
        dice.push(random::below(s, "battleDice", &event_id, 6)? + 1);
    }
    let seed = random::below(s, "battleSeed", &event_id, i32::MAX as usize)?;
    let buffs = battle_buffs(s, p, &theme)?;
    let property = s.get(PROPERTY).or_internal("缺少战斗属性")?;
    let zone = s
        .get_i64(&["rlv2", "current", "player", "cursor", "zone"])
        .or_internal("缺少战斗区域")?
        .to_string();
    let zone_id = s
        .get_str(&["rlv2", "current", "map", "zones", &zone, "id"])
        .or_internal("缺少区域定义")?;
    let sky = zone_id.starts_with("zone_sky_");
    let protect = sky || encounter["source"] == "duel" || encounter["source"] == "shop";
    let mut battle = json!({"state":1,"chestCnt":0,"goldTrapCnt":0,"diceRoll":dice,"boxInfo":boxes,"tmpChar":[],"sanity":0,
        "unKeepBuff":buffs,"isFailProtect":protect,"seed":seed});
    if let Some(snapshot) =
        ext::ext_get(s, &["rlv2", "run", "snapshots", &zone, &stage]).filter(|_| sky)
    {
        battle["battleSnapshot"] = snapshot;
    }
    let login = report::login_time_of(s);
    let node = encounter["visit"]["node"].clone();
    let weather = s
        .get(&["rlv2", "current", "module", "weather"])
        .unwrap_or_default();
    let ending = if info.i64_or_zero("IsBoss") != 0 && encounter["visit"]["exit"] == true {
        map::final_ending(s, p, &stage)?
    } else {
        None
    };
    let accepted = json!({"battleId":id,"ts":now,"login":login,"squad":squad,"roster":roster,"property":property,
        "level":info.str("LevelId"),"linkedStage":info.str("LinkedStageId"),"difficulty":info.i64_or_zero("Difficulty"),
        "boss":info.i64_or_zero("IsBoss")!=0,"elite":info.i64_or_zero("IsElite")!=0,"floor":map::floor(s)?,
        "sky":sky,"zone":zone,"zoneId":zone_id,"ending":ending,"weatherEye":node.is_string()&&weather["eye"]==node,
        "carry":s.get(&["rlv2","current","module","fragment","troopCarry"]),"tmpHP":s.get_i64_or_zero(&["rlv2","current","buff","tmpHP"])});
    encounter.as_object_mut().or_internal("场次无效")?.extend(
        accepted
            .object_entries()
            .map(|(k, v)| (k.clone(), v.clone())),
    );
    content["battle"] = battle;
    event::update(s, &event_id, content)?;
    ext::ext_set(s, ACTIVE, encounter)?;
    Ok(id)
}

pub fn start_queued_battle(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    stage: &str,
    squad: &Value,
) -> RuleResult<String> {
    accept(s, p, now, stage, squad, None)
}
pub fn move_and_battle_start(
    s: &mut PlayerState,
    p: &Context<'_>,
    now: i64,
    to: &Value,
    squad: &Value,
) -> RuleResult<String> {
    if let Some(id) = ext::ext_get_str(s, &["rlv2", "battle", "battleId"]) {
        return Ok(id);
    }
    let node = map::arrive(s, p, now, to)?;
    let stage = node
        .field_str("stage")
        .or_bad_request("该节点还没有可进入的战斗")?;
    queue(s, stage, "map")?;
    accept(s, p, now, stage, squad, None)
}
pub fn grid_move_and_battle_start(
    s: &mut PlayerState,
    p: &Context<'_>,
    now: i64,
    route: &Value,
    stage: &str,
    squad: &Value,
    id: &str,
) -> RuleResult<Vec<Value>> {
    let node = map::walk(s, p, now, route)?;
    let selected = node.field_str("stage").or_bad_request("格点没有战斗")?;
    queue(s, selected, "grid")?;
    accept(s, p, now, stage, squad, Some(id))?;
    Ok(vec![])
}

fn count_fact(s: &mut PlayerState, path: &[&str], n: i64) -> RuleResult {
    let value = ext::ext_get_i64(s, path).unwrap_or_default() + n;
    ext::ext_set_i64(s, path, value)?;
    Ok(())
}

fn month_team(s: &mut PlayerState, p: &Package, stats: &Value) -> RuleResult {
    let Some(id) = s.get_str(&["rlv2", "current", "game", "predefined"]) else {
        return Ok(());
    };
    let Some(team) = resource::detail(s, p)?.dict_record("MonthSquad", &id) else {
        return Ok(());
    };
    let Some(desc) = team.nonempty_str("TaskDes") else {
        return Ok(());
    };
    let member = team
        .records("TeamChars")
        .next()
        .or_internal("月度小队缺少任务干员")?;
    let unit = member
        .nonempty_str("TeamTmplId")
        .or_else(|| member.nonempty_str("TeamCharId"))
        .or_internal("月度干员未指定")?;
    let mut value = 0;
    if desc.contains("开启") {
        for row in stats["skillTrigStats"].array_items() {
            let key = &row["Key"];
            if key["charId"] != unit {
                continue;
            }
            let name = p
                .record("skill_table", "Skills", key["skillId"].str_or_empty())
                .and_then(|r| r.records("Levels").next())
                .and_then(|r| r.nonempty_str("Name"));
            if name.is_some_and(|name| desc.contains(name)) {
                value += row["Value"].i64_or_zero();
            }
        }
    } else {
        for row in stats["charStats"].array_items() {
            let key = &row["Key"];
            if key["counterType"] != "SPAWN" {
                continue;
            }
            let id = key["charId"].str_or_empty();
            let matches = match unit {
                "char_248_mgllan" => id.starts_with("token_10005_mgllan_drone"),
                "char_2023_ling" => id.starts_with("token_10020_ling_soul"),
                "char_249_mlyss" => id == "token_10030_mlyss_wtrman",
                "char_003_kalts" => id == "token_10002_kalts_mon3tr",
                _ => id == unit,
            };
            if matches {
                value += row["Value"].i64_or_zero();
            }
        }
    }
    count_fact(s, &["rlv2", "run", "facts", "monthTeam"], value)
}

fn record(
    s: &mut PlayerState,
    p: &Package,
    accepted: &Value,
    report: &Value,
    facts: &BattleFacts,
    won: bool,
    perfect: bool,
) -> RuleResult {
    let stage = accepted["stage"].str_or_empty();
    runtime::count(s, "cntKillEnemy", facts.kills)?;
    let stats = &report["battleData"]["stats"];
    month_team(s, p, stats)?;
    let mut sea = 0;
    for entry in stats["enemyStats"].array_items() {
        let key = &entry["Key"];
        if !matches!(key.field_str("counterType"), Some("HP_ZERO" | "FALLDOWN"))
            || key["isInvalidKilled"] == true
            || key["isInvalidKilled"] == 1
        {
            continue;
        }
        let Some(id) = key.field_str("enemyId") else {
            continue;
        };
        let n = entry["Value"].i64_or_zero();
        count_fact(s, &["rlv2", "run", "facts", "kills", id], n)?;
        let tags = p
            .record_list("enemy_database", "Enemies", id)
            .and_then(|levels| levels.table(0))
            .and_then(|level| level.table("EnemyData"))
            .and_then(|enemy| enemy.table("EnemyTags"))
            .and_then(|tags| tags.list("MValue"));
        if dtnext_data::record::strings(tags).any(|tag| tag == "seamonster") {
            sea += n;
        }
    }
    super::scene::mission::battle(s, p, &accepted["roster"], won, facts.kills, sea)?;
    for (id, v) in stats["enemyStats"].object_entries() {
        let killed = v
            .field_i64("killedCnt")
            .or_else(|| v.field_i64("killCnt"))
            .unwrap_or_default();
        count_fact(s, &["rlv2", "run", "facts", "kills", id], killed)?;
    }
    for (id, count) in stats["simpleEvents"].object_entries() {
        count_fact(
            s,
            &["rlv2", "run", "facts", "stageEvents", stage, id],
            count.i64_or_zero(),
        )?;
    }
    if won {
        count_fact(s, &["rlv2", "run", "facts", "stages", stage], 1)?;
        runtime::count(
            s,
            if accepted["boss"] == true {
                "cntBattleBoss"
            } else if accepted["elite"] == true {
                "cntBattleElite"
            } else {
                "cntBattleNormal"
            },
            1,
        )?;
        if perfect {
            runtime::count(s, "cntPerfectBattle", 1)?;
        }
        for id in accepted["roster"]
            .array_items()
            .filter_map(|v| v.field_str("charId"))
        {
            if accepted["elite"] == true {
                count_fact(s, &["rlv2", "run", "facts", "eliteWithChar", id], 1)?;
            }
            if id.ends_with("_tinman") {
                runtime::count(s, "tinmanWins", 1)?;
            }
        }
    }
    Ok(())
}

pub fn battle_finish(
    s: &mut PlayerState,
    p: &Context<'_>,
    now: i64,
    data: &str,
) -> RuleResult<(BattleFacts, BattleFinish)> {
    battle_finish_with_data(s, p, now, data, None)
}

pub fn battle_finish_with_data(
    s: &mut PlayerState,
    p: &Context<'_>,
    now: i64,
    data: &str,
    sky_snapshot: Option<&str>,
) -> RuleResult<(BattleFacts, BattleFinish)> {
    let (id, content) = event::front(s, event::Kind::Battle)?;
    let accepted = ext::ext_get(s, ACTIVE).or_bad_request("当前没有战斗")?;
    RuleError::reject_if(
        content["battle"]["state"] != 1 || accepted["event"] != id,
        "战斗尚未开始",
    )?;
    let stage = accepted["stage"].str_or_empty();
    let report = report::match_stage_report(
        data,
        accepted["login"].i64_or_zero(),
        accepted["battleId"].str_or_empty(),
        stage,
    )
    .or_bad_request("战报不属于当前战斗")?;
    let (_, complete_state, kills) = report::report_fields(&report);
    RuleError::reject_if(
        !matches!(complete_state, 1..=3),
        "战报缺少本场战斗的完成状态",
    )?;
    let before = &accepted["property"];
    let hp = before["hp"]["current"].i64_or_zero();
    let shield = before["shield"].i64_or_zero();
    let temp = accepted["tmpHP"].i64_or_zero();
    let remaining = report["battleData"]["stats"]
        .field_i64("leftHp")
        .or_else(|| report.field_i64("remainingLifePoint"))
        .or_else(|| report["battleData"]["stats"].field_i64("remainingLifePoint"));
    let raw = report
        .field_i64("damage")
        .or_else(|| report.field_i64("lifePointReduce"))
        .or_else(|| remaining.map(|v| hp + shield + temp - v))
        .unwrap_or(0)
        .max(0);
    let lost_shield = (raw - temp).clamp(0, shield);
    let damage = (raw - temp - lost_shield).clamp(0, hp);
    let victory = complete_state >= 2 && damage < hp;
    let protected = !victory && content["battle"]["isFailProtect"] == true;
    let actual = if protected { 0 } else { damage };
    let perfect = victory && actual == 0;
    let facts = BattleFacts {
        complete_state,
        kills,
        damage: raw,
    };
    let mut pushes = vec![];
    let previous = before["conPerfectBattle"].i64_or_zero();
    s.set_i64(
        &["rlv2", "current", "player", "property", "hp", "current"],
        hp - actual,
    )?;
    s.set_i64(
        &["rlv2", "current", "player", "property", "shield"],
        shield - lost_shield,
    )?;
    s.set_i64(
        &["rlv2", "current", "player", "property", "conPerfectBattle"],
        if perfect { previous + 1 } else { 0 },
    )?;
    ext::ext_set(
        s,
        &["rlv2", "run", "battleData"],
        json!({"stage":stage,"damage":raw,"shield":lost_shield,"hp":actual,"kills":kills,"perfect":perfect,"victory":victory,"protected":protected}),
    )?;
    record(s, p, &accepted, &report, &facts, victory, perfect)?;
    super::settle::refresh_inner(s, p)?;
    if let Some(snapshot) = sky_snapshot.filter(|_| accepted["sky"] == true) {
        ext::ext_set(
            s,
            &[
                "rlv2",
                "run",
                "snapshots",
                accepted["zone"].str_or_empty(),
                stage,
            ],
            json!(snapshot),
        )?;
    }
    event::consume(s, &id)?;
    ext::ext_remove(s, ACTIVE)?;
    if runtime::theme(s)? == "rogue_3" {
        let gained = i64::from(actual > 0);
        resource::grant(s, p, now, "rogue_3_chaos", gained, "battle", &mut pushes)?;
        s.set_i64(
            &["rlv2", "current", "module", "chaos", "lastBattleGain"],
            gained,
        )?;
    }
    if victory && accepted["source"] == "chase" {
        resource::grant(
            s,
            p,
            now,
            "rogue_6_relic_fight_30",
            1,
            "battle",
            &mut pushes,
        )?;
        ext::ext_set_i64(s, &["rlv2", "run", "carrySteps"], -1)?;
    }
    effect::after_battle(s, p, now, victory, &mut pushes)?;
    let ending = accepted.field_str("ending");
    let final_battle = if victory {
        ending.is_some()
    } else {
        !protected
    };
    if accepted["source"] == "shop" {
        pushes.extend(super::shop::battle_result(s, p, now, victory)?);
    } else if final_battle {
        if victory {
            map::passed(s, accepted["zoneId"].str_or_empty())?;
        }
        lifecycle::terminate(
            s,
            p,
            now,
            victory,
            ending.filter(|_| victory),
            if victory { "victory" } else { "defeat" },
        )?;
    } else if victory {
        if accepted["weatherEye"] == true {
            s.set_value(&["rlv2", "current", "module", "weather"], Value::Null)?;
            (p.services.weather_clear)(s, p, now, "rogue_6")?;
        }
        reward::publish(
            s,
            p,
            now,
            &accepted,
            &report,
            &content["battle"],
            actual,
            lost_shield,
            &mut pushes,
        )?;
    } else {
        pushes.extend(map::finish_visit(s, p, now)?);
    }
    Ok((
        facts,
        BattleFinish {
            victory,
            final_battle,
            push_messages: pushes,
        },
    ))
}
