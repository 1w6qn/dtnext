use super::{effect, event, random, resource, runtime};
use crate::Context;
use dtnext_rules_core::{character, ext, prelude::*};
use std::collections::VecDeque;

mod candidates;
pub(super) use candidates::{guest, profile};
use candidates::{Offer, Offers};

pub(super) const PROFESSIONS: [&str; 8] = [
    "pioneer", "warrior", "tank", "sniper", "caster", "medic", "support", "special",
];
const STASH: &[&str] = &["rlv2", "current", "inventory", "stashRecruit"];
const TROOP: &[&str] = &["rlv2", "current", "troop", "chars"];
const QUEUE: &[&str] = &["rlv2", "run", "queuedTickets"];

pub fn enable_hope_pricing(s: &mut PlayerState) -> RuleResult {
    ext::ext_set_i64(s, &["rlv2", "hopePricingRevision"], 3)?;
    Ok(())
}

fn ticket(s: &mut PlayerState, index: &str) -> RuleResult<Value> {
    s.get(&["rlv2", "current", "inventory", "recruit", index])
        .or_bad_request("招募券不存在")
}

fn write(s: &mut PlayerState, index: &str, data: &Value) -> RuleResult {
    s.set_value(&["rlv2", "current", "inventory", "recruit", index], data)?;
    Ok(())
}

fn allocate(s: &mut PlayerState, now: i64, id: &str, source: &str) -> RuleResult<String> {
    let index = resource::next_instance(s, "t")?;
    let initial = source == "opening";
    write(
        s,
        &index,
        &json!({"index":index,"id":id,"state":0,"list":[],"result":null,"ts":now,
        "from":if initial{"initial"}else{source},"mustExtra":0,"needAssist":initial}),
    )?;
    Ok(index)
}

pub(super) fn issue(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    id: &str,
    count: i64,
    source: &str,
) -> RuleResult {
    let mut queue: VecDeque<String> = ext::ext_read(s, QUEUE)?.unwrap_or_default();
    for _ in 0..count {
        let index = allocate(s, now, id, source)?;
        if source != "opening" {
            queue.push_back(index);
        }
    }
    if source != "opening" {
        ext::ext_write(s, QUEUE, &queue)?;
        activate_next(s, p)?;
    }
    Ok(())
}

fn activate_next(s: &mut PlayerState, p: &Package) -> RuleResult {
    if event::first_kind(s) == Some(event::Kind::Recruit) {
        return Ok(());
    }
    let mut queue: VecDeque<String> = ext::ext_read(s, QUEUE)?.unwrap_or_default();
    if let Some(index) = queue.pop_front() {
        ext::ext_write(s, QUEUE, &queue)?;
        activate(s, p, &index)?;
    }
    Ok(())
}

pub(super) fn add_month_team(
    s: &mut PlayerState,
    p: &Package,
    team: Record<'_>,
) -> RuleResult<Vec<String>> {
    let mut shown = Vec::new();
    for row in team.records("TeamChars") {
        let id = row
            .nonempty_str("TeamCharId")
            .or_internal("月度小队成员缺少干员编号")?;
        let tmpl = row.nonempty_str("TeamTmplId");
        let mut base = guest(p, id, "MONTHLY")?;
        if let Some(target) = tmpl {
            let grade = base.as_object().or_internal("月度小队干员格式错误")?;
            let mut profiles = Map::new();
            for template in [id, target] {
                let mut build = character::initial_template_profile(p, grade, id, template)
                    .or_internal("月度小队缺少职业形态")?;
                if let Some(skills) = build.get_mut("skills").and_then(Value::as_array_mut) {
                    for skill in skills {
                        skill["specializeLevel"] = json!(3);
                    }
                }
                candidates::equip_preset(p, template, &mut build)?;
                profiles.insert(template.to_owned(), Value::Object(build));
            }
            base["tmpl"] = Value::Object(profiles);
            base["currentTmpl"] = json!(target);
        }
        let mut unit = profile(p, &base, tmpl, false)?;
        let index = troop_id(s);
        unit["type"] = json!("MONTHLY");
        unit["instId"] = json!(index);
        s.set_value(&["rlv2", "current", "troop", "chars", &index], unit)?;
        ext::ext_set(
            s,
            &["rlv2", "run", "origins", &index],
            json!({"snapshot":base}),
        )?;
        shown.push(id.to_owned());
    }
    Ok(shown)
}

pub fn choose_initial_recruit_set(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    select: &str,
) -> RuleResult {
    let (event_id, content) = event::front(s, event::Kind::GameInitRecruitSet)?;
    let options = &content["initRecruitSet"]["option"];
    let group = options
        .array_items()
        .find(|v| *v == select)
        .or_else(|| select.parse::<usize>().ok().and_then(|i| options.get(i)))
        .and_then(Value::as_str)
        .or_bad_request("未发布该招募组合")?;
    let theme = runtime::theme(s)?;
    let detail = resource::detail(s, p)?;
    let mut jobs = match group {
        "recruit_group_1" => vec!["pioneer", "sniper", "special"],
        "recruit_group_2" => vec!["tank", "caster", "sniper"],
        "recruit_group_3" => vec!["warrior", "support", "medic"],
        "recruit_group_4" => vec!["pioneer", "support", "special"],
        "recruit_group_5" => vec!["tank", "caster", "medic"],
        "recruit_group_c4" => vec!["sniper_sp", "caster_sp", "sniper", "caster"],
        "recruit_group_c5" | "recruit_group_c9" => vec!["warrior_sp", "tank_sp", "warrior", "tank"],
        "recruit_group_c10" => vec!["support_sp", "medic_sp", "support", "medic"],
        "ro3_recruit_group_c1" => vec!["all", "all"],
        _ if group == "recruit_group_random" || group.starts_with("recruit_group_m") => {
            let mut result = Vec::new();
            if group == "recruit_group_random" {
                result.push(PROFESSIONS[random::below(s, "recruit", group, PROFESSIONS.len())?]);
            }
            for pool in [
                ["pioneer", "warrior", "tank", "special"],
                ["sniper", "caster", "medic", "support"],
            ] {
                result.push(pool[random::below(s, "recruit", group, pool.len())?]);
            }
            result
        }
        _ => {
            return Err(RuleError::internal(format!(
                "未绑定招募组合 {theme}/{group}"
            )))
        }
    };
    let mut indices = Vec::new();
    for (i, job) in jobs.drain(..).enumerate() {
        let suffix = if i == 0 && group == "recruit_group_random" {
            if matches!(theme.as_str(), "rogue_4" | "rogue_5" | "rogue_6") {
                "_vip"
            } else {
                "_sp"
            }
        } else {
            ""
        };
        let mut id = format!("{theme}_recruit_ticket_{job}{suffix}");
        let initial = format!("{id}_init");
        if detail.dict_record("RecruitTickets", &initial).is_some() {
            id = initial;
        }
        detail
            .dict_record("RecruitTickets", &id)
            .or_internal("缺少开局券定义")?;
        indices.push(allocate(s, now, &id, "opening")?);
    }
    for e in effect::active(s, detail)
        .iter()
        .filter(|e| e.key == "initial_recruit_reward")
    {
        let target = e.required("id")?;
        for _ in 0..e.num("count") {
            let id = if detail.dict_record("RecruitTickets", target).is_some() {
                target.to_owned()
            } else {
                resource::draw(s, p, target)?
            };
            let ticket = allocate(s, now, &id, "opening")?;
            s.set_value(
                &[
                    "rlv2",
                    "current",
                    "inventory",
                    "recruit",
                    &ticket,
                    "needAssist",
                ],
                json!(false),
            )?;
            indices.push(ticket);
        }
    }
    event::consume(s, &event_id)?;
    let (target, mut next) = event::front(s, event::Kind::GameInitRecruit)?;
    next["initRecruit"]["tickets"] = json!(indices);
    event::update(s, &target, next)
}

fn activate(s: &mut PlayerState, p: &Package, index: &str) -> RuleResult {
    let mut data = ticket(s, index)?;
    RuleError::reject_if(data["state"] != 0, "该券已激活或已使用")?;
    let offers = Offers::new(s, p, &data)?.generate(s, p)?;
    let mut list = Vec::with_capacity(offers.len());
    let mut selections = Map::new();
    for (i, mut offer) in offers.into_iter().enumerate() {
        let key = i.to_string();
        offer.visible["instId"] = json!(key);
        list.push(offer.visible);
        selections.insert(key, offer.snapshot);
    }
    data["state"] = json!(1);
    data["list"] = Value::Array(list);
    write(s, index, &data)?;
    ext::ext_set(
        s,
        &["rlv2", "run", "offers", index],
        Value::Object(selections),
    )?;
    let before = event::first_id(s);
    event::insert(
        s,
        before.as_deref(),
        event::Kind::Recruit,
        json!({"recruit":{"ticket":index}}),
    )?;
    Ok(())
}

pub fn active_recruit_ticket(
    s: &mut PlayerState,
    p: &Package,
    _now: i64,
    index: &str,
) -> RuleResult<bool> {
    if event::first_kind(s) == Some(event::Kind::Recruit) {
        active_ticket(s, index)?;
        return Ok(false);
    }
    let (_, init) = event::front(s, event::Kind::GameInitRecruit)?;
    RuleError::reject_if(
        !init["initRecruit"]["tickets"]
            .array_items()
            .any(|v| v == index),
        "初始招募券不存在",
    )?;
    activate(s, p, index)?;
    Ok(true)
}

fn active_ticket(s: &mut PlayerState, index: &str) -> RuleResult<(String, Value)> {
    let (id, content) = event::front(s, event::Kind::Recruit)?;
    RuleError::reject_if(content["recruit"]["ticket"] != index, "非当前招募券")?;
    Ok((id, ticket(s, index)?))
}

fn finish(
    s: &mut PlayerState,
    p: &Package,
    event_id: &str,
    index: &str,
    mut data: Value,
    result: Value,
) -> RuleResult {
    data["state"] = json!(2);
    data["result"] = result;
    data["list"] = json!([]);
    for key in ["assistList", "starFriendAssistList"] {
        if data.get(key).is_some() {
            data[key] = json!({});
        }
    }
    write(s, index, &data)?;
    ext::ext_remove(s, &["rlv2", "run", "offers", index])?;
    event::consume(s, event_id)?;
    activate_next(s, p)?;
    super::shop::resume_leave(s, p)
}

pub fn close_recruit_ticket(s: &mut PlayerState, p: &Package, index: &str) -> RuleResult<bool> {
    let (id, data) = active_ticket(s, index)?;
    finish(s, p, &id, index, data, Value::Null)?;
    Ok(true)
}

pub struct RecruitOutcome {
    pub changed: bool,
    pub chars: Vec<Value>,
    pub pushes: Vec<Value>,
}

fn troop_id(s: &mut PlayerState) -> String {
    let highest = s
        .object_keys(TROOP)
        .unwrap_or_default()
        .iter()
        .filter_map(|id| id.parse::<u64>().ok())
        .max()
        .unwrap_or_default();
    (highest + 1).to_string()
}

pub(super) fn add_guests(s: &mut PlayerState, p: &Package, list: &str) -> RuleResult {
    for id in list.split(',') {
        let index = troop_id(s);
        let mut unit = guest(p, id, "THIRD_LOW")?;
        unit["instId"] = json!(index);
        s.set_value(&["rlv2", "current", "troop", "chars", &index], unit)?;
        runtime::count(s, "cntRecruitNpc", 1)?;
    }
    Ok(())
}

fn take(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    event_id: &str,
    index: &str,
    data: Value,
    offer: Offer,
) -> RuleResult<RecruitOutcome> {
    let choice = offer.visible;
    let price = choice.field_i64("population").or_internal("缺少招募报价")?;
    let path = &[
        "rlv2",
        "current",
        "player",
        "property",
        "population",
        "cost",
    ];
    let paid = s.get_i64(path).or_internal("缺少已用希望")?;
    let max = s
        .get_i64(&["rlv2", "current", "player", "property", "population", "max"])
        .or_internal("缺少总希望")?;
    RuleError::reject_if(paid + price > max, "希望不足")?;
    let upgrade = choice["isUpgrade"] == true;
    let cure = choice["isCure"] == true;
    let target = if upgrade || cure {
        choice
            .field_str("troopInstId")
            .or_internal("缺少目标干员")?
            .to_owned()
    } else {
        troop_id(s)
    };
    let mut unit = choice.clone();
    for k in ["population", "isUpgrade", "isCure", "troopInstId"] {
        unit.as_object_mut().or_internal("招募候选无效")?.remove(k);
    }
    unit["instId"] = json!(target);
    s.set_value(&["rlv2", "current", "troop", "chars", &target], &unit)?;
    s.set_i64(path, paid + price)?;
    if !cure {
        ext::ext_set(
            s,
            &["rlv2", "run", "origins", &target],
            offer.snapshot["origin"].clone(),
        )?;
        if let Some(credit) = offer.snapshot.field_str("credit") {
            let key = &["rlv2", "run", "usedUpgrades", credit];
            let used = ext::ext_get_i64(s, key).unwrap_or_default();
            ext::ext_set_i64(s, key, used + 1)?;
        }
        runtime::count(
            s,
            if upgrade {
                "cntUpgradeChar"
            } else {
                "cntRecruitChar"
            },
            1,
        )?;
        if runtime::theme(s)? == "rogue_2" {
            super::scene::mission::recruit(s, upgrade)?;
        }
        let key = if upgrade { "upgrades" } else { "recruits" };
        let char_id = unit.field_str("charId").or_internal("缺少招募干员")?;
        let fact = &["rlv2", "run", "facts", key, char_id];
        let previous = ext::ext_get_i64(s, fact).unwrap_or_default();
        ext::ext_set_i64(s, fact, previous + 1)?;
        if !upgrade {
            if let Some(key) = match unit["type"].as_str() {
                Some("ASSIST") => Some("cntRecruitAssist"),
                Some("FREE") => Some("cntRecruitFree"),
                Some("THIRD_LOW" | "THIRD") => Some("cntRecruitNpc"),
                _ => None,
            } {
                runtime::count(s, key, 1)?;
            }
            if let Some(job) =
                character::char_profession(p, unit.field_str("currentTmpl").unwrap_or(char_id))
            {
                let key = &["rlv2", "run", "record", "cntRecruitProfession", &job];
                let n = ext::ext_get_i64(s, key).unwrap_or_default();
                ext::ext_set_i64(s, key, n + 1)?;
            }
        }
    }
    let mut pushes = Vec::new();
    let d = resource::detail(s, p)?;
    let key = if upgrade {
        "upgrade_reward"
    } else {
        "recruit_reward"
    };
    for e in effect::active(s, d)
        .iter()
        .filter(|e| !cure && e.key == key && e.accepts("char_id", unit["charId"].str_or_empty()))
    {
        resource::grant(
            s,
            p,
            now,
            e.required("id")?,
            e.num("count"),
            "buff",
            &mut pushes,
        )?;
    }
    finish(s, p, event_id, index, data, choice.clone())?;
    super::settle::refresh_inner(s, p)?;
    Ok(RecruitOutcome {
        changed: true,
        chars: vec![choice],
        pushes,
    })
}

pub fn recruit_char(
    s: &mut PlayerState,
    c: &Context<'_>,
    now: i64,
    index: &str,
    option: &str,
) -> RuleResult<RecruitOutcome> {
    let (id, data) = active_ticket(s, index)?;
    let visible = data["list"]
        .array_items()
        .find(|v| v["instId"] == option)
        .cloned()
        .or_bad_request("招募候选不存在")?;
    let snapshot =
        ext::ext_get(s, &["rlv2", "run", "offers", index, option]).or_internal("招募来源缺失")?;
    take(s, c, now, &id, index, data, Offer { visible, snapshot })
}

pub fn get_ticket_assist_list(
    s: &mut PlayerState,
    p: &Package,
    index: &str,
    profession: &str,
    list: &[Value],
) -> RuleResult<bool> {
    let (_, mut data) = active_ticket(s, index)?;
    RuleError::reject_if(data["needAssist"] != true, "当前券不支持助战")?;
    let rules = Offers::new(s, p, &data)?;
    let mut offers = vec![];
    let mut snapshots = Map::new();
    for orig in list {
        let Some(uid) = orig.field_str("uid") else {
            continue;
        };
        for (slot, unit) in orig["assistCharList"].array_items().enumerate() {
            let Some(char_id) = unit.field_str("charId") else {
                continue;
            };
            if character::char_profession(p, char_id).as_deref() != Some(profession) {
                continue;
            }
            let Some(mut offer) = rules.assist(p, unit)? else {
                continue;
            };
            offer.visible["instId"] = json!(offers.len().to_string());
            let mut profile = orig.clone();
            profile["assistSlotIndex"] = json!(slot);
            offers.push(json!({"orig":profile,"recruit":offer.visible}));
            snapshots.insert(format!("{uid}/{char_id}"), offer.snapshot);
        }
    }
    data["assistList"][profession] = Value::Array(offers);
    write(s, index, &data)?;
    ext::ext_set(
        s,
        &["rlv2", "run", "offers", index, profession],
        Value::Object(snapshots),
    )?;
    Ok(true)
}

pub fn recruit_assist_char(
    s: &mut PlayerState,
    c: &Context<'_>,
    now: i64,
    index: &str,
    profession: &str,
    uid: &str,
    char_id: &str,
) -> RuleResult<RecruitOutcome> {
    let (id, data) = active_ticket(s, index)?;
    let row = data["assistList"][profession]
        .array_items()
        .find(|r| r["orig"]["uid"] == uid && r["recruit"]["charId"] == char_id)
        .or_bad_request("助战未发布")?;
    let visible = row["recruit"].clone();
    let snapshot = ext::ext_get(
        s,
        &[
            "rlv2",
            "run",
            "offers",
            index,
            profession,
            &format!("{uid}/{char_id}"),
        ],
    )
    .or_internal("缺少助战快照")?;
    take(s, c, now, &id, index, data, Offer { visible, snapshot })
}

pub fn stash_recruit_ticket(s: &mut PlayerState, p: &Package, index: &str) -> RuleResult {
    let (id, data) = active_ticket(s, index)?;
    let mapped = resource::detail(s, p)?
        .dict_record("StashableTickets", data["id"].str_or_empty())
        .and_then(|r| r.nonempty_str("StashedTicketId"))
        .or_bad_request("本券不能暂存")?;
    let limit = s
        .get_i64(&["rlv2", "current", "inventory", "stashRecruitLimit"])
        .unwrap_or_default();
    let mut stash = s.get(STASH).unwrap_or_else(|| json!([]));
    let entries = stash.as_array_mut().or_internal("暂存格式无效")?;
    RuleError::reject_if(entries.len() as i64 >= limit, "暂存已满")?;
    entries.push(json!(mapped));
    s.set_value(STASH, stash)?;
    finish(s, p, &id, index, data, Value::Null)
}

pub fn use_stashed_ticket(s: &mut PlayerState, p: &Package, now: i64, id: &str) -> RuleResult {
    let mut stash = s.get(STASH).or_bad_request("无暂存券")?;
    let i = stash
        .array_items()
        .position(|v| v == id)
        .or_bad_request("暂存券不存在")?;
    stash
        .as_array_mut()
        .or_internal("暂存券格式错误")?
        .remove(i);
    s.set_value(STASH, stash)?;
    issue(s, p, now, id, 1, "stash")
}

pub fn sync_owned_troop(s: &mut PlayerState, p: &Package) -> RuleResult {
    if !matches!(event::phase(s)?, event::Phase::Explore | event::Phase::Init) {
        return Ok(());
    }
    for target in s.object_keys(TROOP).unwrap_or_default() {
        let Some(owner) = ext::ext_get_str(s, &["rlv2", "run", "origins", &target, "owner"]) else {
            continue;
        };
        let Some(base) = s.get(&["troop", "chars", &owner]) else {
            continue;
        };
        let path = &["rlv2", "current", "troop", "chars", &target];
        let Some(old) = s.get(path) else {
            continue;
        };
        if old["type"] != "NORMAL" || base["charId"] != old["charId"] {
            continue;
        }
        let mut next = profile(
            p,
            &base,
            old.field_str("currentTmpl"),
            old["upgradePhase"].i64_or_zero() > 0,
        )?;
        for k in ["instId", "type", "charBuff"] {
            next[k] = old[k].clone();
        }
        if old != next {
            s.set_value(path, next)?;
        }
    }
    Ok(())
}
