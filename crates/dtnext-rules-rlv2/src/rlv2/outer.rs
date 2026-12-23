use crate::Context;
use dtnext_data::record::strings;
use dtnext_rules_core::{
    ext::*,
    prelude::*,
    tables::{RLV2_TABLE, SPECIAL_OPERATOR_TABLE},
};
use std::sync::Arc;

mod activity;
mod mission;
mod rewards;
pub use activity::*;
pub use mission::refresh_month_mission;
pub(super) use mission::settle_missions;
pub use rewards::*;

pub(super) fn root(p: &Package) -> RuleResult<Record<'_>> {
    p.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
        .or_internal("缺少集成战略主题表")
}
pub(super) fn detail<'a>(p: &'a Package, t: &str) -> RuleResult<Record<'a>> {
    p.record(RLV2_TABLE, "Details", t)
        .or_bad_request("未知集成战略主题")
}
pub(super) fn topic<'a>(p: &'a Package, t: &str) -> RuleResult<Record<'a>> {
    p.record(RLV2_TABLE, "Topics", t)
        .or_bad_request("缺少主题开放信息")
}
pub(super) fn enroll(d: Record<'_>, row: Record<'_>, now: i64) -> bool {
    row.nonempty_str("EnrollId").is_none_or(|id| {
        d.dict_record("Enrolls", id)
            .and_then(|r| r.i64("EnrollTime"))
            .is_some_and(|time| time <= now)
    })
}
fn mode_id(mode: &str) -> RuleResult<i64> {
    Ok(match mode {
        "EASY" => 1,
        "NORMAL" => 2,
        "HARD" => 3,
        "MONTH_TEAM" => 5,
        "CHALLENGE" => 6,
        _ => return Err(RuleError::bad_request("未知探索模式")),
    })
}
pub(super) fn difficulty<'a>(d: Record<'a>, mode: &str, grade: i64) -> RuleResult<Record<'a>> {
    let id = mode_id(mode)?;
    d.records("Difficulties")
        .find(|r| r.i64("ModeDifficulty") == Some(id) && r.i64_or_zero("Grade") == grade)
        .or_bad_request("该主题未配置此模式和难度")
}
fn normal(d: Record<'_>) -> RuleResult<Record<'_>> {
    d.records("Init")
        .find(|r| r.i64("ModeId") == Some(2) && r.i64_or_zero("ModeGrade") == 0)
        .or_internal("主题缺少常规初始配置")
}
fn fill_missing(v: &mut Value, defaults: Value) {
    if v.is_null() {
        *v = defaults;
    } else if let (Some(dst), Value::Object(fields)) = (v.as_object_mut(), defaults) {
        for (key, value) in fields {
            fill_missing(dst.entry(key).or_insert(Value::Null), value)
        }
    }
}
fn unlock(state: i64) -> Value {
    json!({"state":state,"progress":null})
}
pub fn ensure_outer_theme(
    s: &mut PlayerState,
    _p: &Package,
    t: &str,
    d: &Record<'_>,
    init: &Record<'_>,
) -> RuleResult {
    let base = ["rlv2", "outer", t];
    let mut data = s.get(&base).unwrap_or_default();
    let mut defaults = json!({
        "bank":{"show":false,"current":0,"record":0,"totalPut":0,"reward":{}},
        "buff":{"pointOwned":0,"pointCost":0,"unlocked":{},"score":0},
        "bp":{"point":0,"reward":{}},
        "collect":{"band":{},"relic":{},"capsule":{},"activeTool":{},"mode":{},"modeGrade":{},"recruitSet":{},"pic":{},"bgm":{},"chatV2":{},"endbook":{},"buff":{}},
        "mission":{"updateId":"","refresh":0,"list":[]},
        "record":{"last":0,"modeCnt":{},"endingCnt":{},"stageCnt":{},"bandCnt":{},"bandGrade":{},"history":[],"legacy":[]},
        "monthTeam":{"reward":{},"mission":{}},
        "challenge":{"reward":{},"grade":{},"collect":{"exploreTool":{}}},
        "activity":{"SEED_MODE":{}}
    });
    let c = &mut defaults["collect"];
    for id in strings(init.list("InitialBandRelic"))
        .chain(d.records("BandRef").filter_map(|e| e.str("Key")))
    {
        let built_in = d
            .dict_record("Items", id)
            .is_some_and(|r| r.nonempty_str("UnlockCondDesc").is_none());
        c["band"][id] = unlock(i64::from(built_in));
    }
    for id in strings(init.list("InitialRecruitGroup")) {
        c["recruitSet"][id] = unlock(i64::from(!id.ends_with("_random")));
    }
    for row in d.records("Difficulties") {
        let mode = match row.i64_or_zero("ModeDifficulty") {
            1 => "EASY",
            2 => "NORMAL",
            3 => "HARD",
            5 => "MONTH_TEAM",
            6 => "CHALLENGE",
            _ => continue,
        };
        let grade = row.i64_or_zero("Grade");
        let free = matches!(mode, "EASY" | "NORMAL");
        c["mode"][mode] = unlock(i64::from(free));
        let status = if free && row.nonempty_str("UnlockText").is_none() {
            2
        } else if t == "rogue_2" {
            1
        } else {
            0
        };
        c["modeGrade"][mode][grade.to_string()] = unlock(status);
    }
    for entry in d.records("Challenges").filter_map(|r| r.table("Value")) {
        if let Some(id) = entry.nonempty_str("ChallengeId") {
            defaults["challenge"]["grade"][id] = json!(i64::from(
                entry.nonempty_str("ChallengeUnlockDesc").is_none()
            ));
        }
    }
    fill_missing(&mut data, defaults);
    s.set_value(&base, data)?;
    Ok(())
}
fn sync_theme(s: &mut PlayerState, p: &Package, now: i64, t: &str) -> RuleResult {
    if !p
        .record(RLV2_TABLE, "Topics", t)
        .and_then(|r| r.i64("StartTime"))
        .is_some_and(|v| v <= now)
    {
        return Ok(());
    }
    let d = detail(p, t)?;
    ensure_outer_theme(s, p, t, &d, &normal(d)?)?;
    mission::publish(s, p, now, t, d)
}

pub struct CheckedTheme {
    stamp: dtnext_state::ObjectStamp,
    hash: String,
    at: i64,
}
pub type CheckedRogue6 = CheckedTheme;
pub type CheckedRogue4 = CheckedTheme;
fn refresh(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    t: &str,
    cache: &mut Option<Arc<CheckedTheme>>,
) -> RuleResult {
    let path = ["rlv2", "outer", t];
    if cache.as_ref().is_some_and(|c| {
        c.at == now
            && c.hash == p.content_hash
            && s.object_stamp(&path).is_some_and(|v| c.stamp.matches(&v))
    }) {
        return Ok(());
    }
    sync_theme(s, p, now, t)?;
    *cache = s.object_stamp(&path).map(|stamp| {
        Arc::new(CheckedTheme {
            stamp,
            hash: p.content_hash.clone(),
            at: now,
        })
    });
    Ok(())
}
pub fn sync_rogue_6(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    cache: &mut Option<Arc<CheckedRogue6>>,
) -> RuleResult {
    refresh(s, p, now, "rogue_6", cache)
}
pub fn sync_rogue_4(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    cache: &mut Option<Arc<CheckedRogue4>>,
) -> RuleResult {
    refresh(s, p, now, "rogue_4", cache)
}
pub fn sync_rogue_5(s: &mut PlayerState, p: &Package, now: i64) -> RuleResult {
    sync_theme(s, p, now, "rogue_5")
}
pub fn sync_rogue_3(s: &mut PlayerState, p: &Package, now: i64) -> RuleResult {
    for t in ["rogue_1", "rogue_2", "rogue_3"] {
        sync_theme(s, p, now, t)?
    }
    Ok(())
}
pub fn set_pinned(s: &mut PlayerState, p: &Package, id: Option<&str>) -> RuleResult<bool> {
    if let Some(t) = id.filter(|v| !v.is_empty()) {
        topic(p, t)?;
    }
    Ok(s.set_value(&["rlv2", "pinned"], json!(id))?)
}
pub fn owned_at_start(s: &mut PlayerState, t: &str) -> bool {
    ext_get_str(s, &["rlv2", "run", "owned", t]).is_some()
}
pub fn training_progress(s: &mut PlayerState, id: &str) -> Value {
    ext_get(s, &["rlv2", "training", id]).unwrap_or_default()
}
pub(super) fn begin(
    s: &mut PlayerState,
    p: &Context<'_>,
    now: i64,
    t: &str,
    mode: &str,
    grade: i64,
    predefined: Option<&str>,
    activity: Option<&str>,
) -> RuleResult {
    let info = topic(p, t)?;
    RuleError::reject_if(info.i64_or_zero("StartTime") > now, "主题尚未开放")?;
    sync_theme(s, p, now, t)?;
    let d = detail(p, t)?;
    let row = difficulty(d, mode, grade)?;
    RuleError::reject_if(!enroll(d, row, now), "当前难度尚未开放")?;
    let active = activity.filter(|id| !id.is_empty());
    let allowed = s.get_i64_or_zero(&["rlv2", "outer", t, "collect", "mode", mode, "state"]) > 0;
    RuleError::reject_if(!allowed, "当前模式尚未解锁")?;
    let key = grade.to_string();
    let grade_path = [
        "rlv2",
        "outer",
        t,
        "collect",
        "modeGrade",
        mode,
        &key,
        "state",
    ];
    if let Some(id) = active {
        activity::bind(s, d, now, t, id, mode, grade)?;
        for edition in (p.services.collection_editions)(s, p, now) {
            (p.services.advance_collection)(
                s,
                p,
                now,
                &edition,
                "Rlv2CreateWithAct",
                1,
                &|args| args.get(1).is_some_and(|v| v == t) && args.get(3).is_some_and(|v| v == id),
            )?;
        }
    } else {
        if mode == "NORMAL" {
            let status = s.get_i64_or_zero(&grade_path);
            RuleError::reject_if(
                status == 0 || (t == "rogue_2" && status < 2),
                "难度尚未解锁",
            )?;
        }
        s.set_i64(&grade_path, 2)?;
    }
    if mode == "MONTH_TEAM" {
        let id = predefined.or_bad_request("缺少月度小队预设")?;
        let team = d
            .dict_record("MonthSquad", id)
            .or_bad_request("月度小队不存在")?;
        let archived = info.i64("FullStoredTime").is_some_and(|end| now >= end);
        RuleError::reject_if(
            !archived
                && (team.i64_or_zero("StartTime") > now
                    || team.i64("EndTime").is_some_and(|v| v > 0 && v <= now)),
            "月度小队不在开放期",
        )?;
    }
    if mode == "CHALLENGE" {
        let id = predefined.or_bad_request("缺少挑战预设")?;
        RuleError::reject_if(
            s.get_i64_or_zero(&["rlv2", "outer", t, "challenge", "grade", id]) == 0,
            "挑战未开放",
        )?;
        super::settle::start_mission(s, d, id)?;
        if let Some(init) = d
            .records("Init")
            .find(|r| r.str("PredefinedId") == Some(id))
        {
            ext_set_i64(
                s,
                &["rlv2", "run", "initialPopulation"],
                init.i64_or_zero("InitialPopulation"),
            )?;
        }
    }
    s.set_i64(&["rlv2", "outer", t, "record", "last"], now)?;
    for id in p
        .keys(SPECIAL_OPERATOR_TABLE, "OperatorBasicData")
        .unwrap_or_default()
    {
        if p.record(SPECIAL_OPERATOR_TABLE, "OperatorBasicData", &id)
            .is_some_and(|v| v.str("TargetId") == Some(t))
            && s.has_character_or_template(&id)
        {
            ext_set(s, &["rlv2", "run", "owned", t], json!(id))?;
            break;
        }
    }
    Ok(())
}

pub fn seed_template_mode_access(s: &mut PlayerState, c: &Context<'_>, now: i64) -> RuleResult {
    for t in c.keys(RLV2_TABLE, "Topics").unwrap_or_default() {
        if topic(c, &t)?.i64_or_zero("StartTime") > now {
            continue;
        }
        sync_theme(s, c, now, &t)?;
        let d = detail(c, &t)?;
        for row in d.records("Difficulties").filter(|r| enroll(d, *r, now)) {
            let mode = match row.i64_or_zero("ModeDifficulty") {
                1 => "EASY",
                2 => "NORMAL",
                3 => "HARD",
                5 => "MONTH_TEAM",
                6 => "CHALLENGE",
                _ => continue,
            };
            s.set_i64(&["rlv2", "outer", &t, "collect", "mode", mode, "state"], 1)?;
            s.set_i64(
                &[
                    "rlv2",
                    "outer",
                    &t,
                    "collect",
                    "modeGrade",
                    mode,
                    &row.i64_or_zero("Grade").to_string(),
                    "state",
                ],
                2,
            )?;
        }
        for group in ["band", "recruitSet"] {
            for id in s
                .object_keys(&["rlv2", "outer", &t, "collect", group])
                .unwrap_or_default()
            {
                s.set_i64(&["rlv2", "outer", &t, "collect", group, &id, "state"], 1)?;
            }
        }
        for id in s
            .object_keys(&["rlv2", "outer", &t, "challenge", "grade"])
            .unwrap_or_default()
        {
            let path = ["rlv2", "outer", &t, "challenge", "grade", &id];
            if s.get_i64_or_zero(&path) == 0 {
                s.set_i64(&path, 1)?;
            }
        }
    }
    Ok(())
}
pub fn seed_template_rogue_4_node_upgrades(
    s: &mut PlayerState,
    c: &Context<'_>,
    now: i64,
) -> RuleResult {
    let t = "rogue_4";
    if !c
        .record(RLV2_TABLE, "Topics", t)
        .and_then(|v| v.i64("StartTime"))
        .is_some_and(|v| v <= now)
    {
        return Ok(());
    }
    let module = c
        .record(RLV2_TABLE, "Modules", t)
        .and_then(|r| r.table("NodeUpgrade"))
        .or_internal("缺少节点升级表")?;
    for row in module.records("NodeUpgradeDataMap") {
        let ty = row.str("Key").or_internal("节点类型缺失")?;
        let ids: Vec<_> = row
            .table("Value")
            .or_internal("节点升级数据缺失")?
            .records("PermItemList")
            .filter_map(|r| r.nonempty_str("UpgradeId"))
            .collect();
        s.set_value(
            &[
                "rlv2",
                "outer",
                t,
                "collect",
                "nodeUpgrade",
                ty,
                "unlockList",
            ],
            json!(ids),
        )?;
    }
    Ok(())
}
