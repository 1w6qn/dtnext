use crate::rlv2::runtime::pending::EventKind;
use crate::rlv2::common::RunSection;
use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use super::super::battle_reward::RunRewards;
use super::super::*;

const THEME: &str = "rogue_6";
const OUTER: &[&str] = &["rlv2", "outer", THEME];
const OUTER_RECORD: &[&str] = &["rlv2", "outer", THEME, "record"];
const LAST_SUPPORT: &[&str] = &["rlv2", "progress", THEME, "lastNormalSupport"];
const STANDARD_GROUP: &[&str] = &["rlv2", "progress", THEME, "standardRecruitGroupUsed"];
const PLAYED_NORMAL: &[&str] = &["rlv2", "progress", THEME, "playedNormal"];
const RUN_SEED: &[&str] = &["rlv2", "run", "seed"];
const RECRUIT_GROUP: &[&str] = &["rlv2", "run", "initialRecruitGroup"];
const OPENING_LEGACY: &[&str] = &["rlv2", "run", "openingLegacy"];
const PRACTITIONER: &[&str] = &["rlv2", "run", "practitioner"];
const FAILURE_RECORDING: &str = "rogue_6_relic_fight_29";
const FAILURE_RECORDING_REVISION: &[&str] = &["rlv2", "failureRecordingRevision"];

fn failure_support(pkg: &Package, grade: i64) -> bool {
    super::super::difficulty_effects::at(pkg, THEME, "NORMAL", 0).enabled("failure.support")
        && !super::super::difficulty_effects::at(pkg, THEME, "NORMAL", grade).enabled("failure.supportStop")
}

fn can_recover_failure_support(pkg: &Package, record: &Value) -> bool {
    // 显式空数组表示下一次开局已消耗资格，含在 4 档及以上开局。
    if !record["legacy"].is_null() {
        return false;
    }
    record["history"].array_items()
        .filter(|run| run["mode"].as_str() == Some("NORMAL"))
        .filter_map(|run| {
            let ended = run["endTs"].as_i64().filter(|ts| *ts > 0)?;
            Some((ended, run))
        })
        .max_by_key(|(ended, _)| *ended)
        .is_some_and(|(_, run)| {
            run["result"].as_i64() == Some(0)
                && run["modeGrade"].as_i64().is_some_and(|grade| failure_support(pkg, grade))
        })
}

pub(in crate::rlv2) fn run_seed(state: &mut PlayerState, current: &Value) -> u64 {
    crate::ext::ext_get_str(state, RUN_SEED)
        .and_then(|value| u64::from_str_radix(&value, 16).ok())
        .or_else(|| crate::ext::ext_get(state,&["rlv2","run","randomRoot"])
            .filter(|r|r["version"].as_u64()==Some(1)).and_then(|r|r["value"].as_u64()))
        .unwrap_or_else(|| {
            let now = current["game"]["start"].i64_or_zero();
            let uid = state.get(&["status", "uid"]).unwrap_or(Value::Null);
            seed(
                now,
                THEME,
                &format!("run|{uid}|{}", current["game"]["modeGrade"]),
            )
        })
}

fn played_normal(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, PLAYED_NORMAL) == Some(1)
        || state.get_i64_or_zero(&["rlv2", "outer", THEME, "buff", "score"])
            > 0
        || state.get_i64_or_zero(&["rlv2", "outer", THEME, "record", "modeCnt", "NORMAL"])
            > 0
}

fn practitioner_grade(outer: &Value) -> Option<i64> {
    let collect = &outer["collect"];
    if collect["modeGrade"].is_null() {
        // 客户端将旧 mode 字典里的解锁值视为已使用。
        return collect["mode"]["MONTH_TEAM"]["state"]
            .as_i64()
            .filter(|state| *state > 0)
            .map(|_| 2);
    }
    collect["modeGrade"]["MONTH_TEAM"]["0"]["state"]
        .as_i64()
        .filter(|state| *state > 0)
}

pub(super) fn practitioner_unlocked(state: &mut PlayerState, outer: &Value) -> bool {
    practitioner_grade(outer).is_some()
        || outer["record"]["stageCnt"]
            .as_object()
            .is_some_and(|stages| stages.values().any(|count| count.i64_or_zero() > 0))
        || played_normal(state)
}

pub(super) fn unlock_practitioner(outer: &mut Value) {
    let status = practitioner_grade(outer).unwrap_or(1);
    let grade = &mut outer["collect"]["modeGrade"]["MONTH_TEAM"]["0"];
    if grade["state"].as_i64() != Some(status) {
        *grade = json!({"state": status});
    }
}

pub(in crate::rlv2) fn random_group_unlocked(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, STANDARD_GROUP).map_or_else(|| played_normal(state), |n| n == 1)
}

pub(crate) fn settle_normal_opening(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    outer: &mut Value,
    grade: i64,
    won: bool,
) -> RuleResult {
    if !random_group_unlocked(state) {
        let used = current.pointer("/map/zones/1000").is_some()
            && crate::ext::ext_get(state, RECRUIT_GROUP).is_some_and(|group| {
                matches!(
                    group.as_str(),
                    Some(
                        "recruit_group_1"
                            | "recruit_group_2"
                            | "recruit_group_3"
                            | "recruit_group_4"
                            | "recruit_group_5"
                    )
                )
            });
        crate::ext::ext_set_i64(state, STANDARD_GROUP, i64::from(used))?;
    }
    crate::ext::ext_set_i64(state, PLAYED_NORMAL, 1)?;
    unlock_practitioner(outer);
    let support = current.pointer("/map/zones/1002").is_some();
    crate::ext::ext_set_i64(state, LAST_SUPPORT, i64::from(support))?;

    let mut legacy = rogue_6_relics::instances(current)
        .filter_map(|(_, item)| item["id"].as_str())
        .filter(|id| match *id {
            "rogue_6_legacy_03" | "rogue_6_legacy_04" | "rogue_6_legacy_05"
            | "rogue_6_legacy_06" | "rogue_6_legacy_07" | "rogue_6_legacy_08"
            | "rogue_6_legacy_09" => support,
            rogue_6_progress::FAILURE_SUPPORT => false,
            id => id.starts_with("rogue_6_legacy_"),
        })
        .collect::<std::collections::BTreeSet<_>>();
    if !won && failure_support(pkg, grade) {
        legacy.insert(rogue_6_progress::FAILURE_SUPPORT);
    }
    outer["record"]["legacy"] = json!(legacy);
    Ok(())
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    args: &CreateGameArgs,
    mode: &str,
    now: i64,
) -> RuleResult<Option<Value>> {
    RuleError::reject_if(current_theme(state).is_some(), "请先结算当前集成战略对局")?;
    RuleError::reject_if(authored_reopen_cooldown_active(state, pkg, THEME, mode, now), "黑流树海尚在重新开局冷却中")?;
    match mode {
        "NORMAL" if args.predefined_id.as_deref().is_none_or(str::is_empty) => {
            rogue_6_progress::check_entry(state, detail, args.mode_grade, now)?;
            Ok(None)
        }
        "MONTH_TEAM" if args.mode_grade == 0 => {
            let outer = state.get(OUTER).unwrap_or(Value::Null);
            RuleError::reject_if(!practitioner_unlocked(state, &outer), "请先完成一次常规行动")?;
            let id = args.predefined_id.as_deref().unwrap_or_default();
            let member = monthly::monthly_member(pkg, detail, THEME, id, now).or_bad_request("该实践者列表未开放")?;
            monthly::build_character(pkg, THEME, member).map(Some)
        }
        _ => Err(RuleError::bad_request("黑流树海不支持此行动模式和保密等级")),
    }
}

pub(in crate::rlv2) fn abort(state: &mut PlayerState) -> RuleResult {
    if let Some(legacy) = crate::ext::ext_get(state, OPENING_LEGACY) {
        state.set_value(&["rlv2", "outer", THEME, "record", "legacy"], legacy)?;
    }
    crate::rlv2::settle::clear_current(state)
}

fn practitioner_relic(id: &str) -> Option<&'static str> {
    // 已开放期数的固定藏品没有写在 MonthSquad；按实践者列表逐期核对。
    match id {
        "month_team_1" => Some("rogue_6_relic_legacy_21"),
        "month_team_2" => Some("rogue_6_relic_fight_25"),
        "month_team_3" => Some("rogue_6_relic_legacy_79"),
        "month_team_4" => Some("rogue_6_relic_hand_5"),
        "month_team_5" => Some("rogue_6_relic_fight_1"),
        _ => None,
    }
}

fn pending_band_items(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    init: &Record<'_>,
    game: &Value,
) -> Value {
    let ids = vec_strings(init, "InitialBandRelic");
    if game["mode"].as_str() == Some("MONTH_TEAM") {
        let opening = game["predefined"].str_or_empty();
        let superseded = match opening {
            "month_team_1" | "month_team_2" | "month_team_3" | "month_team_4" => "rogue_6_band_18",
            "month_team_5" => "rogue_6_band_17",
            _ => "",
        };
        return band_options(ids.into_iter().filter(|id| id != superseded));
    }
    let band = state
        .get(&["rlv2", "outer", THEME, "collect", "band"])
        .unwrap_or_default();
    let unlocked = state.get(&["rlv2", "outer", THEME, "buff", "unlocked"]);
    let refs = band_ref_rows(detail);
    let rules = super::super::growth_bands::for_package(pkg);
    band_options(
        ids.iter()
            .filter(|id| {
                refs.iter()
                    .find(|(key, _)| key == *id)
                    .is_none_or(|(_, row)| row.band_level == 0)
                    && band[id.as_str()]["state"].as_i64().is_some_and(|n| n > 0)
            })
            .map(|id| {
                training_effects::account_band(state, pkg, THEME, id)
                    .or_else(|| rules.upgrade(THEME, id, &refs, &ids, unlocked.as_ref(), game))
                    .unwrap_or(id.as_str()).to_owned()
            }),
    )
}

pub(in crate::rlv2) fn prepare(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    init: &Record<'_>,
    game: &mut Value,
    pool_config: Option<&RunPoolConfig>,
    practitioner: Option<Value>,
) -> RuleResult<Vec<Value>> {
    let normal = game["mode"].as_str() == Some("NORMAL");
    let mut legacy = Vec::new();
    let mut support = false;
    if normal {
        let record = state.get(OUTER_RECORD).unwrap_or_default();
        support = crate::ext::ext_get_i64(state, LAST_SUPPORT)
            .map_or_else(|| has_reached_zone3(&record), |n| n == 1);
        legacy = record["legacy"].array_items()
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect();
        if crate::ext::ext_get_i64(state, FAILURE_RECORDING_REVISION) == Some(1)
            && can_recover_failure_support(pkg, &record)
        {
            legacy.push(rogue_6_progress::FAILURE_SUPPORT.to_owned());
        }
        if !legacy.is_empty() {
            crate::ext::ext_set(state, OPENING_LEGACY, json!(legacy))?;
        }
        state.set_value(&["rlv2", "outer", THEME, "record", "legacy"], json!([]))?;
    }
    game["outer"] = json!({"support":support,"legacy":[]});

    let mode = game["mode"].str_or_empty();
    let grade = game["modeGrade"].i64_or_zero();
    let mut mode_relics: Vec<_> = scrap::legacy_mode_gifts(pkg, &legacy, mode, grade)
        .into_iter()
        .filter_map(|item| item["id"].as_str().map(str::to_owned))
        .collect();
    if let Some(id) = game["predefined"].as_str().and_then(practitioner_relic) {
        mode_relics.push(id.to_owned());
    }
    let mut events = OpeningEvents::default();
    events.mode_relics(&mode_relics);
    if let Some(character) = practitioner {
        events.push(EventKind::GameInitTeam, "initTeam", json!({
            "chars":[{"charId":character["charId"],"tmplId":character["currentTmpl"],
                "uniEquipIdOfChar":character["currentEquip"],"type":"MONTHLY"}],
            "team":game["predefined"],
        }));
        crate::ext::ext_set(state, PRACTITIONER, character)?;
    }
    let bands = pending_band_items(state, pkg, detail, init, game);
    RuleError::internal_if(bands.as_object().is_none_or(Map::is_empty), "黑流树海没有可选分队")?;
    events.bands(bands);
    events.gifts(init_gift_items(pkg, THEME, &legacy));
    let run_seed = run_seed(state, &json!({"game":game}));
    crate::ext::ext_set(state, RUN_SEED, json!(format!("{run_seed:016x}")))?;
    if support {
        let mut choices = startbuff_choices(pkg, THEME, detail, crate::rlv2::random::RunRandom::load(state)?.derive(crate::rlv2::random::RngDomain::Opening, &["support"]), pool_config)?;
        let extra = scrap::apply_legacy_choices(pkg, &legacy, &mut choices, detail);
        if choices.as_object().is_some_and(|rows| !rows.is_empty()) {
            events.support(THEME, choices, extra);
        }
    }
    let groups = recruit_groups(init, !normal || random_group_unlocked(state));
    RuleError::internal_if(groups.is_empty(), "黑流树海没有可选初始招募组合")?;
    events.recruit(groups, None);
    Ok(events.finish(THEME))
}

fn authored_support<'a>(
    pkg: &Package,
    detail: &Record<'a>,
    choice: &str,
) -> RuleResult<(&'a str, i64, i64)> {
    let parse = || {
        let row = detail.dict_record("Choices", choice)?;
        let id = row.table("DisplayData")?.nonempty_str("ItemId")?;
        let desc = row.nonempty_str("Description")?;
        let positive = |n: &str| n.parse::<i64>().ok().filter(|n| *n > 0);
        match choice {
            "choice_ro6_startbuff_2" if super::super::economy::NativeResource::Gold.id(detail) == Some(id) => {
                let amount = desc.strip_prefix("获得<@ro6.get>")?.strip_suffix("</>源石锭")?;
                Some((id, positive(amount)?, 0))
            }
            "choice_ro6_startbuff_3" if roguelike_item_type(pkg, detail, id).as_deref() == Some("MAX_WEIGHT") => {
                let (cost, amount) = desc.strip_prefix("消耗<@ro6.lose>")?.strip_suffix("</>")?
                    .split_once("</>源石锭，零件箱容量<@ro6.get>+")?;
                Some((id, positive(amount)?, positive(cost)?))
            }
            _ => None,
        }
    };
    parse().or_internal("原包未提供可验证的黑流开局支援奖励")
}

pub(in crate::rlv2) fn choose_support(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    mut current: Value,
    choice: &str,
    now: i64,
    _pool_config: Option<&RunPoolConfig>,
) -> RuleResult<SelectChoiceOutcome> {
    let mut player = current["player"].clone();
    let event = player["pending"].get_mut(0).ok_or_else(out_of_order)?;
    let field = match event["type"].as_str() {
        Some("GAME_INIT_SUPPORT") => "initSupport",
        Some("GAME_INIT_SUPPORT_MULTI") => "initSupportMulti",
        _ => return Err(out_of_order()),
    };
    let scene = &mut event["content"][field]["scene"];
    if !scene["choices"]
        .get(choice)
        .is_some_and(|v| v.as_bool() == Some(true) || v.as_i64() == Some(1))
    {
        return Err(RuleError::bad_request("该开局支援不可选择"));
    }
    let remaining = scene["chance"].as_i64().unwrap_or(1);
    if remaining > 1 {
        scene["choices"]
            .as_object_mut()
            .expect("validated support choices")
            .remove(choice);
        scene["chance"] = json!(remaining - 1);
    } else {
        player["pending"]
            .as_array_mut()
            .expect("validated support pending")
            .remove(0);
    }

    let mut pushes = Vec::new();
    match choice {
        "choice_ro6_startbuff_4" => {
            RuleError::reject_if(player["property"]["hp"]["max"].i64_or_zero() <= 2, "目标生命上限不足")?;
            add_hp(&mut player, "max", -2);
            clamp_hp_current(&mut player);
        }
        "choice_ro6_startbuff_6" => {
            RuleError::reject_if(current["module"]["scrap"]["limit"].i64_or_zero() < 1, "零件箱容量不足")?;
            pushes.extend(scrap::adjust_limit(&mut current, -1)?);
        }
        _ => {}
    }

    let item = match choice {
        "choice_ro6_startbuff_2" | "choice_ro6_startbuff_3" => {
            use super::super::economy::{ResourceQuote, SpendKind};
            let (id, amount, cost) = authored_support(pkg, detail, choice)?;
            if cost > 0 {
                ResourceQuote::single(SpendKind::Gold, cost)?.pay_parts(&mut player, &mut current)?;
            }
            Some((id.to_owned(), amount))
        }
        "choice_ro6_startbuff_1" | "choice_ro6_startbuff_4" | "choice_ro6_startbuff_5" | "choice_ro6_startbuff_6" => {
            // The original description specifies a rarity/category, not pool membership.
            return Err(super::reward_pools::missing(choice));
        }
        _ => detail.dict_record("Choices", choice).and_then(|row| {
            let id = row.table("DisplayData")?.str("ItemId")?;
            id.starts_with("rogue_6_start_").then(|| (id.to_owned(), 1))
        }),
    };
    let (id, count) = item.or_internal("黑流树海开局支援奖励缺失")?;
    let id = rogue_6_difficulty::relic_variant(pkg, &current, &id)
        .map(str::to_owned)
        .unwrap_or(id);
    let reward = json!({"id":id,"count":count});
    pushes.extend(RunRewards::new(pkg, THEME, detail, now).item(state, &mut player, &mut current, &reward)?);
    save(state, &mut current, player, false)?;
    Ok(SelectChoiceOutcome {
        items: vec![reward],
        push_messages: pushes,
    })
}

fn out_of_order() -> RuleError {
    RuleError::bad_request("请先完成当前黑流树海开局步骤")
}

pub(in crate::rlv2) fn choose_band(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    select: &str,
) -> RuleResult<Vec<Value>> {
    use crate::rlv2::{
        buffs::{OpeningEffect, Phase, View},
        runtime::{opening::BandPlan, profile::Topic},
    };
    let mut current = state.get(&["rlv2", "current"]).ok_or_else(out_of_order)?;
    let mut player = current["player"].clone();
    let Some(BandPlan { pending, item: id, .. }) = BandPlan::select(&player, Topic::Rogue6, select)? else {
        return Ok(Vec::new());
    };
    pending.install(&mut player);
    add_inventory_relic(&mut current, &id, now);
    training_effects::apply_band(state, pkg, THEME, &id, &mut current["troop"])?;
    let effects = View::new(THEME).with_package(pkg).with_band(&id).selected(Phase::Opening);
    let mut pushes = scrap::apply_band(state, pkg, &mut current, &id, &effects, now)?;
    let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
    for effect in effects.opening() {
        match effect {
            OpeningEffect::LevelLimitUp { delta } => add_property_i64(&mut player, "maxLevel", delta),
            OpeningEffect::ItemCover { id: "rogue_6_hp", count } => {
                player["property"]["hp"] = json!({"current":count,"max":count});
            }
            OpeningEffect::ImmediateReward { id: reward, count }
                if reward != "rogue_6_max_weight"
                    && !reward.starts_with("pool_scrap_")
                    && scrap::kind(pkg, reward).is_none() =>
            {
                pushes.extend(rogue_6_relics::grant_effect(
                    state, pkg, &detail, &mut current, &mut player, reward, count, now,
                    &format!("band|{id}|{reward}"),
                )?);
            }
            _ => {}
        }
    }
    save(state, &mut current, player, false)?;
    Ok(pushes)
}

pub(in crate::rlv2) fn finish_event(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(out_of_order)?;
    let mut player = current["player"].clone();
    if player["state"].as_str() != Some("INIT") {
        return Err(out_of_order());
    }
    let pending = player["pending"].as_array().ok_or_else(out_of_order)?;
    let head = pending.first().ok_or_else(out_of_order)?;
    let kind = head["type"].str_or_empty();
    let pushes = match kind {
        "GAME_INIT_TEAM" => {
            let character =
                crate::ext::ext_get(state, PRACTITIONER).ok_or_else(out_of_order)?;
            current["troop"]["chars"]["1"] = character;
            crate::ext::ext_remove(state, PRACTITIONER)?;
            player["pending"]
                .as_array_mut()
                .expect("validated opening pending")
                .remove(0);
            save(state, &mut current, player, false)?;
            Vec::new()
        }
        "GAME_INIT_MODE_RELIC" | "GAME_INIT_GIFT" => {
            let mode_relic = kind == "GAME_INIT_MODE_RELIC";
            let items = if mode_relic {
                head["content"]["initModeRelic"]["items"]
                    .as_array()
                    .ok_or_else(out_of_order)?
                    .iter()
                    .map(|id| json!({"id":id,"count":1}))
                    .collect()
            } else {
                head["content"]["initGift"]["items"]
                    .as_array()
                    .cloned()
                    .ok_or_else(out_of_order)?
            };
            let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
            player["pending"]
                .as_array_mut()
                .expect("validated opening pending")
                .remove(0);
            let mut pushes = Vec::new();
            for item in &items {
                let failure_recording = mode_relic
                    && item["id"].as_str() == Some(FAILURE_RECORDING);
                if failure_recording {
                    if let Some(relics) = current["inventory"]["relic"].as_object_mut() {
                        // 不能让旧存档的空槽占住唯一藏品名额。
                        relics.retain(|_, relic| {
                            relic["id"].as_str() != Some(FAILURE_RECORDING)
                                || relic["count"].as_i64().is_some_and(|count| count > 0)
                        });
                    }
                }
                pushes.extend(RunRewards::new(pkg, THEME, &detail, now)
                    .item(state, &mut player, &mut current, item)?);
                if failure_recording
                    && !rogue_6_relics::instances(&current).any(|(_, relic)| {
                        relic["id"].as_str() == Some(FAILURE_RECORDING)
                            && relic["count"].as_i64().is_some_and(|count| count > 0)
                    })
                {
                    // 没有实际写入时保留此步骤，不能把展示当成已发放。
                    return Err(RuleError::internal("特勤任务影像未能写入本局藏品栏"));
                }
            }
            save(state, &mut current, player, false)?;
            pushes
        }
        "GAME_INIT_RECRUIT" | "RECRUIT" if crate::rlv2::recruit::initial_tickets_processed(pending, &current) => {
            enter_first_floor(state, pkg, &mut current, player, now)?
        }
        _ => return Err(out_of_order()),
    };
    Ok(pushes)
}

fn enter_first_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    mut player: Value,
    now: i64,
) -> RuleResult<Vec<Value>> {
    if let Some(cursor) = super::super::exploration::saved_floor_cursor(current, &player, 1000, true)? {
        player["cursor"] = cursor;
        player["pending"] = json!([]);
        player["state"] = json!("WAIT_MOVE");
        state.save_part(RunSection::Player, player)?;
        return Ok(Vec::new());
    }
    let map_seed = run_seed(state, current);
    let unlocked = development::run_unlocked(state);
    let extra_ap = native_growth::amount(pkg, THEME, unlocked.as_ref(), Growth::FirstFloorAp, None)
        + i64::from(current["game"]["mode"].as_str() == Some("MONTH_TEAM"));
    let mut pushes = Vec::new();
    let cursor = rogue_6_mechanics::enter_floor(
        state, pkg, current, 1, now, map_seed, extra_ap, false, false, &mut pushes,
    )?;
    let zone = cursor["zone"].as_i64().ok_or_else(out_of_order)?;
    player["state"] = json!("WAIT_MOVE");
    player["pending"] = json!([]);
    player["trace"] = json!([cursor]);
    player["cursor"] = cursor;
    training_effects::first_floor(state, pkg, current)?;
    pushes.extend(
        rogue_6_relics::triggers::enter_floor(state, pkg, current, &mut player, "zone_1", false, now)?,
    );
    rogue_6_bands::on_enter_floor(state, pkg, current, &mut player, zone, false, now)?;
    crate::ext::ext_remove(state, OPENING_LEGACY)?;
    crate::ext::ext_set_i64(state, &["rlv2", "run", "exploring"], 1)?;

    let start = &player["cursor"]["position"];
    let mut adjacent: Vec<_> = current["map"]["zones"][zone.to_string()]["nodes"].object_entries()
        .filter_map(|(id, node)| {
            let pos = &node["pos"];
            (pos["x"] == start["x"] && pos["y"] != start["y"]).then_some(id.clone())
        })
        .collect();
    adjacent.sort_unstable_by(|a, b| b.cmp(a));
    if !adjacent.is_empty() {
        pushes.push(push::node_change(adjacent));
    }
    save(state, current, player, true)?;
    Ok(pushes)
}

fn save(state: &mut PlayerState, current: &mut Value, player: Value, map: bool) -> RuleResult {
    for section in ["inventory", "troop", "module", "record", "buff"] {
        state.set_value(&["rlv2", "current", section], current[section].take())?;
    }
    if map {
        state.save_part(RunSection::Map, current["map"].take())?;
    }
    state.save_part(RunSection::Player, player)?;
    Ok(())
}
