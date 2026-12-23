use super::{
    event::{self, Phase},
    map, outer, random, resource,
    runtime::{self, Theme},
    settle, topic,
};
use dtnext_data::record::{key_values, strings};
use dtnext_rules_core::{ext, prelude::*, tables::RLV2_TABLE};

#[derive(Debug, Clone, Copy)]
pub enum Rogue6PoolRevision {
    RarityV1,
}
pub struct CreateGameArgs {
    pub theme: String,
    pub mode: String,
    pub mode_grade: i64,
    pub predefined_id: Option<String>,
    pub activity_id: Option<String>,
    pub rogue_6_pool_revision: Rogue6PoolRevision,
}

fn mode(input: &str) -> RuleResult<(&'static str, i64)> {
    Ok(match input.to_ascii_uppercase().as_str() {
        "EASY" | "1" => ("EASY", 1),
        "NORMAL" | "2" => ("NORMAL", 2),
        "HARD" | "3" => ("HARD", 3),
        "MONTH_TEAM" | "5" => ("MONTH_TEAM", 5),
        "CHALLENGE" | "6" => ("CHALLENGE", 6),
        _ => return Err(RuleError::bad_request("未知探索模式")),
    })
}

fn opening_bonuses(s: &mut PlayerState, p: &Package, theme: &str) -> RuleResult<[i64; 4]> {
    let mut bonus = [0; 4];
    let unlocked = s
        .get(&["rlv2", "outer", theme, "buff", "unlocked"])
        .unwrap_or_default();
    if unlocked.object_entries().next().is_none() {
        return Ok(bonus);
    }
    let tree = outer::developments(p, theme)?;
    for (id, active) in unlocked.object_entries() {
        if active == false || active == 0 || active.is_null() {
            continue;
        }
        let Some(entry) = tree.dict_record("Developments", id) else {
            continue;
        };
        for effect in entry.records("BuffDisplayInfo") {
            let slot = match effect.str("DisplayType") {
                Some("display_hp") => 0,
                Some("display_gold") => 1,
                Some("display_squad_capacity") => 2,
                Some("display_population") => 3,
                _ => continue,
            };
            bonus[slot] += effect.i64_or_zero("DisplayNum");
        }
    }
    Ok(bonus)
}

pub fn create_game(
    s: &mut PlayerState,
    ctx: &crate::Context<'_>,
    now: i64,
    args: &CreateGameArgs,
    map_config: Option<&Value>,
    pool_config: Option<&Value>,
) -> RuleResult<Vec<Value>> {
    RuleError::reject_if(event::phase(s)? != Phase::NoRun, "尚有未结束的探索")?;
    let t = args.theme.as_str();
    let topic_id = Theme::parse(t)?;
    let (mode, mode_id) = mode(&args.mode)?;
    let grade = args.mode_grade;
    let preset = args.predefined_id.as_deref().filter(|v| !v.is_empty());
    let detail = ctx
        .record(RLV2_TABLE, "Details", t)
        .or_internal("主题缺失 Details")?;
    let init = detail
        .records("Init")
        .find(|r| {
            r.i64_or_zero("ModeId") == mode_id
                && r.i64_or_zero("ModeGrade") == grade
                && r.nonempty_str("PredefinedId") == preset
        })
        .or_bad_request("主题没有对应模式、难度和预设的开局配置")?;
    let row = detail
        .records("Difficulties")
        .find(|r| r.i64_or_zero("ModeDifficulty") == mode_id && r.i64_or_zero("Grade") == grade)
        .or_internal("缺少难度配置")?;
    let equiv = row.i64_or_zero("EquivalentGrade");
    let table = detail.table("DetailConst").or_internal("缺少主题常量")?;
    let level_table = preset
        .and_then(|id| table.dict_record("PredefinedLevelTable", &format!("{mode}_{grade}_{id}")))
        .and_then(|v| v.list("Levels"))
        .or_else(|| table.list("PlayerLevelTable"))
        .or_internal("缺少指挥等级表")?;
    let top = level_table.len();
    let ending = key_values(detail.list("Endings"))
        .next()
        .map(|(k, _)| k)
        .or_internal("缺少主题结局")?;
    ext::ext_set(
        s,
        &["rlv2", "run"],
        json!({"nextEvent":0,"nextItem":0,"record":{},"facts":{},"passedZones":[]}),
    )?;
    if let Some(config) = map_config {
        ext::ext_set(s, &["rlv2", "run", "customMap"], config.clone())?;
    }
    if let Some(config) = pool_config {
        ext::ext_set(s, &["rlv2", "run", "customPools"], config.clone())?;
    }
    if topic_id == Theme::Black {
        let revision = match args.rogue_6_pool_revision {
            Rogue6PoolRevision::RarityV1 => "rarityV1",
        };
        ext::ext_set(s, &["rlv2", "run", "poolRevision"], json!(revision))?;
    }
    outer::begin(
        s,
        ctx,
        now,
        t,
        mode,
        grade,
        preset,
        args.activity_id.as_deref(),
    )?;
    random::bind(s, t, mode, grade, now, preset)?;
    let [hp, gold, capacity, hope] = opening_bonuses(s, ctx, t)?;
    let initial_hp = init.i64_or_zero("InitialHp") + hp;
    let limit = init.i64_or_zero("InitialMaxHp");
    let module = topic::initial(s, ctx, topic_id, t, mode_id, grade, preset)?;
    let mut game = json!({"mode":mode,"predefined":preset,"theme":t,"outer":{"support":false},"start":now,"modeGrade":grade,"equivalentGrade":equiv});
    if let Some(activity) = args.activity_id.as_deref().filter(|x| !x.is_empty()) {
        game["activity"] = json!(activity);
    }
    let property = json!({"level":1,"exp":0,"maxLevel":top,"gold":init.i64_or_zero("InitialGold")+gold,
        "hp":{"current":initial_hp,"max":if limit>0{limit+hp}else{0}},"capacity":init.i64_or_zero("InitialSquadCapacity")+capacity,
        "shield":init.i64_or_zero("InitialShield"),"population":{"max":init.i64_or_zero("InitialPopulation")+hope,"cost":0},"conPerfectBattle":0});
    let player = json!({"state":"INIT","property":property,"cursor":{"zone":0,"position":null},"trace":[],"pending":[],
        "status":{"bankPut":0},"toEnding":ending,"chgEnding":false});
    let mut consumable = json!({});
    let keys = init.i64_or_zero("InitialKey");
    if keys > 0 {
        let key = detail
            .table("GameConst")
            .and_then(|r| r.nonempty_str("KeyItemId"))
            .or_internal("缺少初始钥匙定义")?;
        consumable[key] = json!(keys);
    }
    s.set_value(
        &["rlv2", "current"],
        json!({"player":player,"record":{"brief":null},"map":{"zones":{}},
        "troop":{"chars":{},"expedition":[],"expeditionReturn":null,"hasExpeditionReturn":false},
        "inventory":{"relic":{},"recruit":{},"trap":null,"consumable":consumable},
        "game":game,"buff":{"tmpHP":0,"capsule":null,"squadBuff":[]},"module":module}),
    )?;
    if let Some(missions) = ext::ext_get(s, &["rlv2", "run", "innerMission"]) {
        s.set_value(&["rlv2", "current", "player", "innerMission"], missions)?;
    }
    if matches!(topic_id, Theme::Black | Theme::Sui) {
        s.set_value(&["rlv2", "current", "inventory", "stashRecruit"], json!([]))?;
        s.set_i64(
            &["rlv2", "current", "inventory", "stashRecruitLimit"],
            if topic_id == Theme::Black { 3 } else { 2 },
        )?;
    }
    if topic_id == Theme::Black && mode == "NORMAL" {
        topic::apply_legacy(s, ctx, now)?;
    }
    let available = |s: &mut PlayerState, category: &str, id: &str| {
        preset.is_some()
            || s.get_i64_or_zero(&["rlv2", "outer", t, "collect", category, id, "state"]) > 0
    };
    let bands: Map<String, Value> = strings(init.list("InitialBandRelic"))
        .filter(|id| available(s, "band", id))
        .enumerate()
        .map(|(i, id)| (i.to_string(), json!({"id":id,"count":1})))
        .collect();
    let groups: Vec<_> = strings(init.list("InitialRecruitGroup"))
        .filter(|id| available(s, "recruitSet", id))
        .collect();
    let mut stages = Vec::new();
    if let Some(items) = preset.and_then(|id| {
        ctx.rule_input::<super::catalog::Catalog>()?
            .initial_items(id)
    }) {
        for item in items {
            detail
                .dict_record("Relics", item)
                .or_internal(&format!("预设物品 {item} 不在当前包中"))?;
        }
        stages.push((event::Kind::GameInitModeRelic, json!({"items":items})));
    }
    if topic_id == Theme::Sami && mode == "CHALLENGE" {
        let items: Map<String, Value> = key_values(detail.list("ExploreTools"))
            .filter(|(id, _)| {
                s.get_i64_or_zero(&[
                    "rlv2",
                    "outer",
                    t,
                    "challenge",
                    "collect",
                    "exploreTool",
                    id,
                    "state",
                ]) > 0
            })
            .enumerate()
            .map(|(i, (id, _))| (i.to_string(), json!({"id":id,"count":1})))
            .collect();
        if !items.is_empty() {
            stages.push((event::Kind::GameInitExploreTool, json!({"items":items})));
        }
    }
    if !bands.is_empty() {
        stages.push((event::Kind::GameInitRelic, json!({"items":bands})));
    }
    if !groups.is_empty() {
        stages.push((event::Kind::GameInitRecruitSet, json!({"option":groups})));
    }
    let team = match preset.and_then(|id| detail.dict_record("MonthSquad", id)) {
        Some(row) => super::recruit::add_month_team(s, ctx, row)?,
        None => Vec::new(),
    };
    stages.push((
        event::Kind::GameInitRecruit,
        json!({"tickets":[],"showChar":team,"team":preset}),
    ));
    let total = stages.len();
    for (i, (kind, mut payload)) in stages.into_iter().enumerate() {
        payload["step"] = json!([i + 1, total]);
        event::insert(s, None, kind, json!({(kind.payload()):payload}))?;
    }
    settle::refresh_inner(s, ctx)?;
    Ok(Vec::new())
}

pub fn choose_initial_relic(
    s: &mut PlayerState,
    p: &crate::Context<'_>,
    now: i64,
    select: &str,
) -> RuleResult<Vec<Value>> {
    let (id, content) = event::front(s, event::Kind::GameInitRelic)?;
    let offer = &content["initRelic"]["items"][select];
    let item = offer.field_str("id").or_bad_request("未发布该分队")?;
    let mut pushes = Vec::new();
    resource::grant(
        s,
        p,
        now,
        item,
        offer["count"].i64_or_zero(),
        "opening",
        &mut pushes,
    )?;
    ext::ext_set(s, &["rlv2", "run", "band"], json!(item))?;
    event::consume(s, &id)?;
    Ok(pushes)
}
pub fn choose_initial_explore_tool(
    s: &mut PlayerState,
    now: i64,
    select: &str,
) -> RuleResult<bool> {
    let (id, data) = event::front(s, event::Kind::GameInitExploreTool)?;
    let item = data["initExploreTool"]["items"]
        .get(select)
        .or_bad_request("未发布该工具")?;
    let tool = item
        .as_str()
        .or_else(|| item.field_str("id"))
        .or_internal("调查装备缺少定义")?;
    s.set_value(
        &["rlv2", "current", "inventory", "exploreTool", tool],
        json!({"id":tool,"ts":now}),
    )?;
    event::consume(s, &id)?;
    Ok(true)
}
pub fn finish_event(
    s: &mut PlayerState,
    p: &crate::Context<'_>,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let kind = event::first_kind(s).or_bad_request("没有可结束的待办")?;
    let (id, content) = event::front(s, kind)?;
    match kind {
        event::Kind::GameInitRecruit | event::Kind::GameInitEnd => {
            for ticket in content["initRecruit"]["tickets"]
                .array_items()
                .filter_map(Value::as_str)
            {
                RuleError::reject_if(
                    s.get_i64(&["rlv2", "current", "inventory", "recruit", ticket, "state"])
                        != Some(2),
                    "初始招募尚未结束",
                )?;
            }
            event::consume(s, &id)?;
            if event::first_id(s).is_none() {
                let record = ext::ext_get(s, &["rlv2", "run", "record"]).unwrap_or_default();
                ext::ext_set_i64(
                    s,
                    &["rlv2", "run", "initialRecruits"],
                    record["cntRecruitChar"].i64_or_zero() + record["cntUpgradeChar"].i64_or_zero(),
                )?;
                ext::ext_set_i64(
                    s,
                    &["rlv2", "run", "initialRelics"],
                    record["relicList"].array_items().len() as i64,
                )?;
                event::begin_exploration(s)?;
                map::enter_first(s, p, now)?;
            }
        }
        event::Kind::GameInitModeRelic => {
            event::consume(s, &id)?;
            let mut pushes = vec![];
            let items = content["initModeRelic"]["items"]
                .as_array()
                .or_internal("缺少初始藏品列表")?;
            ext::ext_set_i64(s, &["rlv2", "run", "predefinedRelics"], items.len() as i64)?;
            for item in items {
                resource::grant(
                    s,
                    p,
                    now,
                    item.as_str().or_internal("无效的开局赠礼")?,
                    1,
                    "opening",
                    &mut pushes,
                )?;
            }
            return Ok(pushes);
        }
        event::Kind::GameInitGift | event::Kind::GameInitSupport | event::Kind::GameInitTeam => {
            event::consume(s, &id)?
        }
        event::Kind::Scene => return super::scene::finish(s, p, now, &id, &content),
        _ => return Err(RuleError::bad_request("此待办须通过对应操作确认")),
    }
    Ok(Vec::new())
}
pub(super) fn finish_visit(s: &mut PlayerState, p: &Package, now: i64) -> RuleResult<Vec<Value>> {
    map::finish_visit(s, p, now)
}
pub(super) fn on_zone_enter(s: &mut PlayerState, p: &Package, now: i64) -> RuleResult {
    super::scene::return_expedition(s)?;
    let mut pushes = Vec::new();
    super::effect::on_zone(s, p, now, &mut pushes)?;
    topic::enter(s, p, now)?;
    settle::refresh_inner(s, p)
}
pub(super) fn terminate(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    success: bool,
    ending: Option<&str>,
    cause: &str,
) -> RuleResult {
    if event::phase(s)? != Phase::Settle {
        let content = settle::freeze(s, p, now, success, ending, cause)?;
        event::settle(s, content)?;
    }
    Ok(())
}
pub(super) fn clear(s: &mut PlayerState) -> RuleResult {
    for key in [
        "player",
        "map",
        "troop",
        "inventory",
        "game",
        "buff",
        "module",
        "record",
    ] {
        s.set_value(&["rlv2", "current", key], Value::Null)?;
    }
    ext::ext_remove(s, &["rlv2", "run"])?;
    ext::ext_remove(s, &["rlv2", "battle"])?;
    Ok(())
}
pub enum GiveUpOutcome {
    Cleared,
    NoRun,
    AlreadySettling,
}
pub fn give_up_game(s: &mut PlayerState, p: &Package, now: i64) -> RuleResult<GiveUpOutcome> {
    match event::phase(s)? {
        Phase::NoRun => return Ok(GiveUpOutcome::NoRun),
        Phase::Settle => return Ok(GiveUpOutcome::AlreadySettling),
        Phase::Init
            if matches!(
                Theme::parse(&runtime::theme(s)?)?,
                Theme::Sami | Theme::Black
            ) =>
        {
            clear(s)?
        }
        _ => terminate(s, p, now, false, None, "abandon")?,
    }
    Ok(GiveUpOutcome::Cleared)
}
