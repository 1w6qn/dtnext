use std::collections::{BTreeMap, BTreeSet};

use dtnext_rules_core::character::{profession_from_mask, CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::squad::{parse_slots, parse_squad_slot, slot_json, SquadSlot};
use anyhow::{ensure, Context as _, Result};
use dtnext_data::{Package, Record};
use serde_json::{json, Map, Value};

use super::{
    add_unique, flag, list, number, roll, run_item, seed, stage, string, Action, Context, INIT_GAP,
    NORM_GAP,
};

const MAX_ROSTER: usize = 12;
const PLAYER_REPO: i64 = 0;
const TEMP_RECRUIT: i64 = 2;
const ROOKIE: i64 = 3;
const ASSIST: i64 = 4;
const DEFEND: i64 = 6;
const RESERVE_OPERATORS: &[&str] = &[
    "char_504_rguard",
    "char_505_rcast",
    "char_506_rmedic",
    "char_507_rsnipe",
    "char_514_rdfend",
];

pub(super) fn apply(ctx: &mut Context<'_>, action: Action, req: &Value) -> Result<Value> {
    match action {
        Action::InitRecruit => initial(ctx, req)?,
        Action::GetDailyRecruitList => {
            let refresh = req["refresh"].as_bool().context("缺少招募刷新标记")?;
            return daily_list(ctx, refresh);
        }
        Action::DailyRecruit => daily(ctx, req)?,
        _ => unreachable!("非重启锚点招募命令"),
    }
    Ok(json!({}))
}

fn character<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    package.record(CHARACTER_TABLE, CHARS_CONTAINER, id)
}

fn owned(ctx: &mut Context<'_>, inst_id: i64) -> Result<Value> {
    ensure!(inst_id > 0, "干员实例编号无效");
    ctx.player
        .get(&["troop", "chars", &inst_id.to_string()])
        .filter(Value::is_object)
        .context("干员尚未持有")
}

fn has_id(values: &Value, id: &str) -> bool {
    list(values).iter().any(|value| value.as_str() == Some(id))
}

fn stationed_here(troop: &Value, id: &str) -> bool {
    has_id(&troop["defend"]["mainIds"], id)
}

fn is_unavailable(troop: &Value, id: &str) -> bool {
    has_id(&troop["defend"]["otherIds"], id)
        || has_id(&troop["removeChar"], id)
        || troop["chars"].as_object().is_some_and(|chars| {
            chars
                .values()
                .any(|entry| entry["charId"] == id && number(&entry["charType"]) != ROOKIE)
        })
}

fn selected_profile(char: &Value, skill: i64, equip: Option<&str>) -> Result<()> {
    let skills = list(&char["skills"]);
    let unlocked = usize::try_from(skill)
        .ok()
        .and_then(|index| skills.get(index))
        .is_some_and(|row| flag(&row["unlock"]));
    ensure!(
        unlocked
            || skills.is_empty() && skill == 0
            || skill == -1 && !skills.iter().any(|row| flag(&row["unlock"])),
        "招募所选技能尚未解锁"
    );
    if let Some(equip) = equip {
        let current = &char["equip"][equip];
        ensure!(
            current.is_object() && !flag(&current["locked"]),
            "招募所选模组尚未解锁"
        );
    }
    Ok(())
}

fn validate_slot(char: &Value, slot: &SquadSlot) -> Result<()> {
    if let Some(active) = &slot.current_tmpl {
        let choices = slot
            .tmpl
            .as_ref()
            .and_then(Value::as_object)
            .context("缺少干员形态技能")?;
        ensure!(choices.contains_key(active), "缺少所选干员形态");
        for (id, choice) in choices {
            let patch = &char["tmpl"][id];
            ensure!(patch.is_object(), "未持有所选干员形态");
            selected_profile(
                patch,
                number(&choice["skillIndex"]),
                choice["currentEquip"].as_str(),
            )?;
        }
    } else {
        ensure!(
            char["tmpl"].as_object().is_none_or(Map::is_empty),
            "缺少所选干员形态"
        );
        selected_profile(char, slot.skill_index, slot.current_equip.as_deref())?;
    }
    Ok(())
}

fn own_slot(ctx: &mut Context<'_>, slot: SquadSlot) -> Result<(Value, SquadSlot)> {
    let mut char = owned(ctx, slot.char_inst_id)?;
    validate_slot(&char, &slot)?;
    let id = string(&char, "charId")?;
    let troop = &ctx.save["current"]["troop"];
    ensure!(
        !is_unavailable(troop, id),
        "干员已入队、派遣或在其他区域驻扎"
    );
    char["charType"] = json!(if stationed_here(troop, id) {
        DEFEND
    } else {
        PLAYER_REPO
    });
    if let Some(favor) = char["favorPoint"].as_f64() {
        char["favorPoint"] = json!(favor.floor() as i64);
    }
    Ok((char, slot))
}

fn insert(
    troop: &mut Value,
    mut char: Value,
    mut slot: SquadSlot,
    counts_today: bool,
) -> Result<()> {
    let slots = troop["slots"].as_array().context("建设编队损坏")?;
    let chars = troop["chars"].as_object().context("建设干员存档损坏")?;
    let inst_id = chars
        .keys()
        .filter_map(|key| key.parse::<i64>().ok())
        .max()
        .unwrap_or(0)
        .max(slots.len() as i64)
        .checked_add(1)
        .filter(|id| i32::try_from(*id).is_ok())
        .context("建设干员编号已耗尽")?;
    let key = inst_id.to_string();
    char["instId"] = json!(inst_id);
    troop["chars"][&key] = char;
    slot.char_inst_id = inst_id;
    troop["slots"]
        .as_array_mut()
        .context("建设编队损坏")?
        .push(slot_json(&slot));
    if counts_today {
        add_unique(&mut troop["currentRecruit"], json!(key))?;
    }
    Ok(())
}

fn total_limit(troop: &Value) -> usize {
    usize::try_from(number(&troop["maxRecruit"]))
        .unwrap_or(0)
        .min(MAX_ROSTER)
}

fn initial(ctx: &mut Context<'_>, req: &Value) -> Result<()> {
    ensure!(
        ctx.save["current"]["state"].as_i64() == Some(INIT_GAP),
        "当前不可进行初始招募"
    );
    let identity = json!({"ownChars": req["ownChars"], "assistFriend": req["assistFriend"]});
    if ctx.private["initialRecruit"]["run"] == ctx.save["current"]["game"]["idx"]
        && ctx.private["initialRecruit"]["request"] == identity
    {
        return Ok(());
    }
    let troop = &ctx.save["current"]["troop"];
    ensure!(list(&troop["slots"]).is_empty(), "初始招募已经完成");
    let required = usize::try_from(number(&stage(ctx)?.1["initialRecruitNum"]))?;
    let slots = parse_slots(&req["ownChars"])?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let assist = &req["assistSnapshot"];
    let has_assist = !req["assistFriend"].is_null();
    ensure!(
        slots.len() + usize::from(has_assist) == required,
        "初始招募人数与关卡要求不符"
    );
    ensure!(
        required > 0 && required <= total_limit(troop),
        "初始招募上限无效"
    );
    let mut team = Vec::with_capacity(required);
    let mut identities = BTreeSet::new();
    for slot in slots {
        let (char, slot) = own_slot(ctx, slot)?;
        ensure!(
            identities.insert(string(&char, "charId")?.to_owned()),
            "重复招募同一干员"
        );
        team.push((char, slot));
    }
    if has_assist {
        let id = string(assist, "charId")?;
        ensure!(character(ctx.package, id).is_some(), "助战干员不存在");
        ensure!(identities.insert(id.to_owned()), "助战干员与本方干员重复");
        let troop = &ctx.save["current"]["troop"];
        ensure!(
            !is_unavailable(troop, id),
            "助战干员已入队、派遣或在其他区域驻扎"
        );
        team.push(assist_slot(assist)?);
    }
    for (char, slot) in team {
        insert(&mut ctx.save["current"]["troop"], char, slot, true)?;
    }
    add_band_rookies(ctx)?;
    ctx.private["initialRecruit"] =
        json!({"run":ctx.save["current"]["game"]["idx"], "request":identity});
    Ok(())
}

fn assist_slot(assist: &Value) -> Result<(Value, SquadSlot)> {
    let mut char = assist.clone();
    for field in ["crisisRecord", "crisisV2Record"] {
        char.as_object_mut().context("助战快照无效")?.remove(field);
    }
    char["charType"] = json!(ASSIST);
    char["skin"] = char["skinId"].clone();
    char["defaultSkillIndex"] = char["skillIndex"].clone();
    let mut selected = json!({
        "charInstId": 0, "skillIndex": assist["skillIndex"], "currentEquip": assist["currentEquip"],
    });
    if let Some(id) = assist["currentTmpl"].as_str().filter(|id| !id.is_empty()) {
        let patch = &assist["tmpl"][id];
        ensure!(patch.is_object(), "助战形态缺失");
        char["tmpl"][id]["skin"] = patch["skinId"].clone();
        selected["currentTmpl"] = json!(id);
        selected["tmpl"] = json!({ id: {"skillIndex": patch["skillIndex"], "currentEquip": patch["currentEquip"]} });
    }
    let slot = parse_squad_slot(&selected)?;
    validate_slot(&char, &slot)?;
    Ok((char, slot))
}

fn record_char(package: &Package, id: &str, char_type: i64) -> Result<Value> {
    let data = character(package, id).context("招募干员不存在")?;
    let phase = if char_type == TEMP_RECRUIT {
        data.list("Phases")
            .map_or(0, |list| list.len().saturating_sub(1))
    } else {
        0
    };
    let level = data
        .list("Phases")
        .and_then(|list| list.table(phase))
        .and_then(|row| row.i64("MaxLevel"))
        .unwrap_or(1);
    let skills: Vec<_> = dtnext_rules_core::character::official_skills(package, id)
        .into_iter()
        .map(|(id, unlock)| {
            json!({
                "skillId": id, "unlock": i64::from(unlock <= phase as i64), "state": 0,
                "specializeLevel": 0, "completeUpgradeTime": -1,
            })
        })
        .collect();
    Ok(json!({
        "instId": 0, "charId": id, "charType": char_type, "level": level, "exp": 0,
        "evolvePhase": phase, "potentialRank": 0, "favorPoint": 0, "gainTime": 0,
        "mainSkillLvl": if phase > 0 { 7 } else { 1 }, "skills": skills, "equip": {},
        "skin": format!("{id}#1"), "defaultSkillIndex": if skills.is_empty() { -1 } else { 0 },
        "currentEquip": null,
    }))
}

fn add_band_rookies(ctx: &mut Context<'_>) -> Result<()> {
    if ctx.save["current"]["band"]["id"] != "band_slaveholder" {
        return Ok(());
    }
    let current = &mut ctx.save["current"];
    let level = number(&current["band"]["level"]).clamp(0, 3) as usize;
    let troop = &mut current["troop"];
    let remaining = total_limit(troop).saturating_sub(list(&troop["slots"]).len());
    let mut candidates: Vec<_> = RESERVE_OPERATORS
        .iter()
        .copied()
        .filter(|id| character(ctx.package, id).is_some())
        .collect();
    let mut rng = seed(ctx.uid, ctx.topic, number(&ctx.private["run"]), "rookies");
    let mut ids = Vec::new();
    for _ in 0..remaining.min(level).min(candidates.len()) {
        let index = roll(&mut rng, candidates.len() as u64) as usize;
        let id = candidates.swap_remove(index);
        let char = record_char(ctx.package, id, ROOKIE)?;
        let slot =
            parse_squad_slot(&json!({"charInstId": 0, "skillIndex": char["defaultSkillIndex"]}))?;
        insert(troop, char, slot, false)?;
        ids.push(id);
    }
    current["effect"]["rookieCharIds"] = json!(ids);
    Ok(())
}

fn daily_state(ctx: &Context<'_>) -> Result<()> {
    ensure!(
        ctx.save["current"]["state"].as_i64() == Some(NORM_GAP),
        "当前不可进行跨天招募"
    );
    Ok(())
}

fn daily_list(ctx: &mut Context<'_>, refresh: bool) -> Result<Value> {
    daily_state(ctx)?;
    let cache = &ctx.private["dailyRecruit"];
    let day = number(&ctx.save["current"]["game"]["day"]);
    let runs = if cache["day"] == day {
        number(&cache["refreshes"]).max(0)
    } else {
        0
    };
    if !refresh && cache["day"] == day && cache["choices"].is_object() {
        return Ok(cache["choices"].clone());
    }
    let constants = &ctx.data["gameConst"];
    let prices = list(&constants["dayPassRecruitRefreshCount"]);
    let price = |index: i64| {
        let index = (index as usize).min(prices.len().saturating_sub(1));
        prices.get(index).map(number).unwrap_or(0)
    };
    let next = runs
        .checked_add(i64::from(refresh))
        .context("招募刷新次数溢出")?;
    let choices = generate_daily(ctx, day, next)?;
    if refresh {
        let coin = string(constants, "dayPassRecruitRefreshItemId")?;
        run_item(ctx, coin, -price(runs))?;
    }
    ctx.save["current"]["troop"]["refreshPrice"] = json!(price(next));
    ctx.private["dailyRecruit"] = json!({"day": day, "refreshes": next, "choices": choices});
    Ok(choices)
}

fn generate_daily(ctx: &Context<'_>, day: i64, refresh: i64) -> Result<Value> {
    let troop = &ctx.save["current"]["troop"];
    let constants = &ctx.data["gameConst"];
    let mut groups = BTreeMap::<i64, BTreeSet<String>>::new();
    let mut temporary = Vec::new();
    let mut ids = ctx
        .package
        .keys(CHARACTER_TABLE, CHARS_CONTAINER)
        .context("缺少招募干员表")?;
    ids.sort_unstable();
    for id in &ids {
        let Some(row) = character(ctx.package, id) else {
            continue;
        };
        if !id.starts_with("char_") || row.bool("IsNotObtainable") == Some(true) {
            continue;
        }
        let Some(profession) = row.i64("Profession") else {
            continue;
        };
        let Some(branch) = row.str("SubProfessionId").filter(|id| !id.is_empty()) else {
            continue;
        };
        if matches!(profession_from_mask(ctx.package, profession), None | Some("TOKEN" | "TRAP")) {
            continue;
        }
        groups
            .entry(profession)
            .or_default()
            .insert(branch.to_owned());
        if !is_unavailable(troop, id) && !stationed_here(troop, id) {
            temporary.push(id);
        }
    }
    let tag = format!("daily-recruit:{day}:{refresh}");
    let mut rng = seed(ctx.uid, ctx.topic, number(&ctx.private["run"]), &tag);
    let class_count = number(&constants["dayPassRecruitProfessionCount"]).max(0) as usize;
    let branch_count = number(&constants["dayPassRecruitSubProfessionCount"]).max(0) as usize;
    let mut professions: Vec<_> = groups.into_values().collect();
    let mut choices = Vec::new();
    let mut remaining = Vec::new();
    for _ in 0..class_count.min(branch_count).min(professions.len()) {
        let index = roll(&mut rng, professions.len() as u64) as usize;
        let mut branches: Vec<_> = professions.swap_remove(index).into_iter().collect();
        let index = roll(&mut rng, branches.len() as u64) as usize;
        choices.push(branches.swap_remove(index));
        remaining.extend(branches);
    }
    while choices.len() < branch_count && !remaining.is_empty() {
        let index = roll(&mut rng, remaining.len() as u64) as usize;
        let branch = remaining.swap_remove(index);
        if !choices.contains(&branch) {
            choices.push(branch);
        }
    }
    let mut temp = Vec::new();
    let probability = constants["tempRecruitPercentage"].as_f64().unwrap_or(0.0);
    if !temporary.is_empty() && (roll(&mut rng, 10_000) as f64) < probability * 10_000.0 {
        let index = roll(&mut rng, temporary.len() as u64) as usize;
        temp.push(record_char(ctx.package, temporary[index], TEMP_RECRUIT)?);
    }
    let rookies = list(&ctx.save["current"]["effect"]["rookieCharIds"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|id| {
            !troop["chars"]
                .as_object()
                .is_some_and(|chars| chars.values().any(|char| char["charId"] == *id))
        })
        .map(|id| record_char(ctx.package, id, ROOKIE))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"subProfessionList": choices, "tempCharList": temp, "rookieCharList": rookies}))
}

fn daily(ctx: &mut Context<'_>, req: &Value) -> Result<()> {
    daily_state(ctx)?;
    let troop = &ctx.save["current"]["troop"];
    ensure!(
        list(&troop["slots"]).len() < total_limit(troop),
        "小队人数已达上限"
    );
    ensure!(
        list(&troop["currentRecruit"]).len() < number(&troop["canRecruit"]).max(0) as usize,
        "本次休整期招募次数已用完"
    );
    let options = daily_list(ctx, false)?;
    let own = &req["ownChar"];
    let third = &req["thirdChar"];
    ensure!(
        own.is_object() ^ third.is_object(),
        "每日招募必须且只能选择一名干员"
    );
    let (char, slot) = if own.is_object() {
        let slot = parse_squad_slot(own)?;
        let (char, slot) = own_slot(ctx, slot)?;
        let id = string(&char, "charId")?;
        let branch = character(ctx.package, id)
            .and_then(|row| row.str("SubProfessionId"))
            .unwrap_or_default();
        ensure!(
            number(&char["charType"]) == DEFEND || has_id(&options["subProfessionList"], branch),
            "干员当前不在待命名单"
        );
        (char, slot)
    } else {
        let id = string(third, "charId")?;
        let char = ["tempCharList", "rookieCharList"]
            .into_iter()
            .flat_map(|key| list(&options[key]))
            .find(|candidate| candidate["charId"].as_str() == Some(id))
            .context("临时干员当前不在待命名单")?
            .clone();
        ensure!(
            !is_unavailable(&ctx.save["current"]["troop"], id),
            "临时干员已经招募或派遣"
        );
        let slot = parse_squad_slot(&json!({
            "charInstId": 0, "skillIndex": third["skillIndex"], "currentEquip": third["currentEquip"],
        }))?;
        validate_slot(&char, &slot)?;
        (char, slot)
    };
    insert(&mut ctx.save["current"]["troop"], char, slot, true)?;
    Ok(())
}

pub(super) fn apply_defend(ctx: &mut Context<'_>, node: &Value, explore: bool) -> Result<()> {
    let zone_id = string(node, "zoneId")?;
    let mut captains = BTreeSet::new();
    let mut unavailable = BTreeSet::new();
    let mut grade = 0;
    let zones = ctx.save["map"]["zone"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    for (zone, record) in zones {
        let defend = &record["defend"];
        let captain = number(&defend["main"]);
        if let Ok(char) = owned(ctx, captain) {
            let id = string(&char, "charId")?.to_owned();
            if explore || zone == zone_id {
                captains.insert(id);
            } else {
                unavailable.insert(id);
            }
        }
        for member in list(&defend["sub"]) {
            let Ok(char) = owned(ctx, number(member)) else {
                continue;
            };
            let id = string(&char, "charId")?;
            unavailable.insert(id.to_owned());
            if zone == zone_id {
                grade += defend_grade(ctx, id, &char);
            }
        }
    }
    ctx.save["current"]["troop"]["defend"] = json!({"mainIds": captains, "otherIds": unavailable});
    let support = &ctx.data["zoneDefendDatas"][zone_id];
    if let Some(items) = list(&support["rewardDataList"])
        .iter()
        .filter(|entry| number(&entry["grade"]) <= grade)
        .max_by_key(|entry| number(&entry["grade"]))
        .and_then(|entry| entry["rewards"].as_object())
    {
        for (id, count) in items {
            run_item(ctx, id, number(count))?;
        }
    }
    Ok(())
}

fn defend_grade(ctx: &Context<'_>, id: &str, char: &Value) -> i64 {
    let rarity = character(ctx.package, id)
        .and_then(|row| row.i64("Rarity"))
        .unwrap_or(0)
        + 1;
    let phase = number(&char["evolvePhase"]);
    let level = number(&char["level"]);
    list(&ctx.data["defendScoreData"])
        .iter()
        .filter(|entry| number(&entry["rarity"]) == rarity)
        .filter(|entry| {
            let required = number(&entry["evolvePhase"]);
            phase > required || phase == required && level >= number(&entry["level"])
        })
        .map(|entry| number(&entry["grade"]))
        .max()
        .unwrap_or(0)
}

pub(super) fn total_defend_grade(ctx: &mut Context<'_>) -> Result<i64> {
    let members: Vec<_> = ctx.save["map"]["zone"]
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(_, zone)| {
            list(&zone["defend"]["sub"])
                .iter()
                .filter_map(Value::as_i64)
        })
        .collect();
    let mut grade = 0;
    for id in members {
        let Ok(char) = owned(ctx, id) else {
            continue;
        };
        grade += defend_grade(ctx, string(&char, "charId")?, &char);
    }
    Ok(grade)
}

pub(super) fn validate_expedition(
    ctx: &mut Context<'_>,
    rule: &Value,
    chars: &[Value],
) -> Result<()> {
    let Some(id) = rule["expeditionId"].as_str().filter(|id| !id.is_empty()) else {
        ensure!(chars.is_empty(), "此选项无需派遣干员");
        return Ok(());
    };
    let expedition = ctx.data["eventExpeditionData"]
        .get(id)
        .context("缺少外勤派遣条件")?;
    let required_count = usize::try_from(number(&expedition["charCount"]))?;
    ensure!(chars.len() == required_count, "外勤派遣人数与要求不符");
    let phase = number(&expedition["minEliteRank"]);
    let mask = number(&expedition["requiredProfession"]);
    let mut selected = BTreeSet::new();
    for inst_id in chars {
        let char = owned(ctx, inst_id.as_i64().context("无效派遣干员编号")?)?;
        let id = string(&char, "charId")?;
        let troop = &ctx.save["current"]["troop"];
        ensure!(
            !is_unavailable(troop, id) && !stationed_here(troop, id),
            "干员已入队、派遣或驻扎"
        );
        ensure!(selected.insert(id.to_owned()), "同一干员不能重复派遣");
        let profession = character(ctx.package, id)
            .and_then(|row| row.i64("Profession"))
            .unwrap_or(0);
        ensure!(
            mask == 0 || profession & mask != 0,
            "干员职业不符合外勤派遣要求"
        );
        ensure!(
            number(&char["evolvePhase"]) >= phase,
            "干员精英阶段不符合外勤派遣要求"
        );
    }
    for id in selected {
        add_unique(&mut ctx.save["current"]["troop"]["removeChar"], json!(id))?;
    }
    Ok(())
}
