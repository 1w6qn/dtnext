//! 黑流树海开局：冻结资格和选项，按客户端事件推进至第一层。

use super::super::battle_reward::grant_reward_item;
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
const RANDOM_GROUP: &str = "recruit_group_random";
const FAILURE_RECORDING: &str = "rogue_6_relic_fight_29";
const FAILURE_RECORDING_REVISION: &[&str] = &["rlv2", "failureRecordingRevision"];

fn can_recover_failure_support(record: &Value) -> bool {
    // 显式空数组表示下一次开局已消耗资格，含在 4 档及以上开局。
    if !record["legacy"].is_null() {
        return false;
    }
    record["history"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|run| run["mode"].as_str() == Some("NORMAL"))
        .filter_map(|run| {
            let ended = run["endTs"].as_i64().filter(|ts| *ts > 0)?;
            Some((ended, run))
        })
        .max_by_key(|(ended, _)| *ended)
        .is_some_and(|(_, run)| {
            run["result"].as_i64() == Some(0)
                && run["modeGrade"].as_i64().is_some_and(|grade| (0..=3).contains(&grade))
        })
}

pub(in crate::rlv2) fn run_seed(state: &mut PlayerState, current: &Value) -> u64 {
    crate::ext::ext_get(state, RUN_SEED)
        .and_then(|value| u64::from_str_radix(value.as_str()?, 16).ok())
        .unwrap_or_else(|| {
            let now = current["game"]["start"].as_i64().unwrap_or(0);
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
        || state
            .get_i64(&["rlv2", "outer", THEME, "buff", "score"])
            .unwrap_or(0)
            > 0
        || state
            .get_i64(&["rlv2", "outer", THEME, "record", "modeCnt", "NORMAL"])
            .unwrap_or(0)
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
            .is_some_and(|stages| stages.values().any(|count| count.as_i64().unwrap_or(0) > 0))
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
    current: &Value,
    outer: &mut Value,
    grade: i64,
    won: bool,
) -> Result<(), RuleError> {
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

    let mut legacy = blackstream_relics::instances(current)
        .filter_map(|(_, item)| item["id"].as_str())
        .filter(|id| match *id {
            "rogue_6_legacy_03" | "rogue_6_legacy_04" | "rogue_6_legacy_05"
            | "rogue_6_legacy_06" | "rogue_6_legacy_07" | "rogue_6_legacy_08"
            | "rogue_6_legacy_09" => support,
            blackstream_progress::FAILURE_SUPPORT => false,
            id => id.starts_with("rogue_6_legacy_"),
        })
        .collect::<std::collections::BTreeSet<_>>();
    if !won && grade <= 3 {
        legacy.insert(blackstream_progress::FAILURE_SUPPORT);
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
) -> Result<Option<Value>, RuleError> {
    if current_theme(state).is_some() {
        return Err(RuleError::bad_request("请先结算当前集成战略对局"));
    }
    let cooldown_field = match mode {
        "NORMAL" => "OrdiModeReOpenCoolDown",
        "MONTH_TEAM" => "MonthModeReOpenCoolDown",
        _ => "",
    };
    let last = state
        .get_i64(&["rlv2", "outer", THEME, "record", "last"])
        .unwrap_or(0);
    let cooldown = pkg
        .root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
        .and_then(|root| root.table("Constant")?.i64(cooldown_field))
        .unwrap_or(0);
    if last > 0 && cooldown > 0 && now < last.saturating_add(cooldown) {
        return Err(RuleError::bad_request("黑流树海尚在重新开局冷却中"));
    }
    match mode {
        "NORMAL" if args.predefined_id.as_deref().is_none_or(str::is_empty) => {
            blackstream_progress::check_entry(state, detail, args.mode_grade, now)?;
            Ok(None)
        }
        "MONTH_TEAM" if args.mode_grade == 0 => {
            let outer = state.get(OUTER).unwrap_or(Value::Null);
            if !practitioner_unlocked(state, &outer) {
                return Err(RuleError::bad_request("请先完成一次常规行动"));
            }
            let id = args.predefined_id.as_deref().unwrap_or_default();
            let char_id = monthly::practitioner(pkg, detail, id, now)
                .ok_or_else(|| RuleError::bad_request("该实践者列表未开放"))?;
            monthly_character(pkg, char_id).map(Some)
        }
        _ => Err(RuleError::bad_request("黑流树海不支持此行动模式和保密等级")),
    }
}

pub(in crate::rlv2) fn abort(state: &mut PlayerState) -> Result<(), RuleError> {
    let mut candidate = state.fork();
    if let Some(legacy) = crate::ext::ext_get(&mut candidate, OPENING_LEGACY) {
        candidate.set_value(&["rlv2", "outer", THEME, "record", "legacy"], legacy)?;
    }
    crate::ext::ext_remove(&mut candidate, &["rlv2", "run"])?;
    crate::rlv2::settle::clear_current(&mut candidate)?;
    *state = candidate;
    Ok(())
}

pub(in crate::rlv2) use practitioner_character as monthly_character;

pub(in crate::rlv2) fn practitioner_character(pkg: &Package, id: &str) -> Result<Value, RuleError> {
    let mut character = mercenary::character(pkg, id, 1)
        .ok_or_else(|| RuleError::internal("实践者养成数据缺失"))?;
    character["type"] = json!("MONTHLY");
    character["potentialRank"] = json!(5);
    character["favorPoint"] = json!(crate::intimacy::load_max_favor(pkg));
    if character["evolvePhase"].as_i64() == Some(2) {
        character["upgradeLimited"] = json!(true);
        character["upgradePhase"] = json!(0);
        for skill in character["skills"].as_array_mut().into_iter().flatten() {
            skill["specializeLevel"] = json!(3);
        }
        if let Some(equip) = crate::equip::catalog::char_equips(pkg, id)
            .into_iter()
            .find(|equip| equip.show_phase == 2)
        {
            character["equip"][&equip.id] = json!({"hide":0,"locked":0,"level":3});
            character["currentEquip"] = json!(equip.id);
        }
    }
    Ok(character)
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
        let opening = game["predefined"].as_str().unwrap_or_default();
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
    let current = json!({"game":game});
    band_options(
        ids.into_iter()
            .filter(|id| {
                refs.iter()
                    .find(|(key, _)| key == id)
                    .is_none_or(|(_, row)| row.band_level == 0)
                    && band[id]["state"].as_i64().is_some_and(|n| n > 0)
            })
            .map(|id| {
                training_effects::account_band(state, pkg, THEME, &id)
                    .or_else(|| development::upgrade_band(pkg, &current, unlocked.as_ref(), &id))
                    .map(str::to_owned)
                    .unwrap_or(id)
            }),
    )
}

fn band_options(ids: impl Iterator<Item = String>) -> Value {
    Value::Object(
        ids.enumerate()
            .map(|(index, id)| (index.to_string(), json!({"id":id,"count":1})))
            .collect(),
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
) -> Result<Vec<Value>, RuleError> {
    let normal = game["mode"].as_str() == Some("NORMAL");
    let mut legacy = Vec::new();
    let mut support = false;
    if normal {
        let record = state.get(OUTER_RECORD).unwrap_or_default();
        support = crate::ext::ext_get_i64(state, LAST_SUPPORT)
            .map_or_else(|| has_reached_zone3(&record), |n| n == 1);
        legacy = record["legacy"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect();
        if crate::ext::ext_get_i64(state, FAILURE_RECORDING_REVISION) == Some(1)
            && can_recover_failure_support(&record)
        {
            legacy.push(blackstream_progress::FAILURE_SUPPORT.to_owned());
        }
        if !legacy.is_empty() {
            crate::ext::ext_set(state, OPENING_LEGACY, json!(legacy))?;
        }
        state.set_value(&["rlv2", "outer", THEME, "record", "legacy"], json!([]))?;
    }
    game["outer"] = json!({"support":support,"legacy":[]});

    let mode = game["mode"].as_str().unwrap_or_default();
    let grade = game["modeGrade"].as_i64().unwrap_or_default();
    let mut mode_relics: Vec<_> = scrap::legacy_mode_gifts(pkg, &legacy, mode, grade)
        .into_iter()
        .filter_map(|item| item["id"].as_str().map(str::to_owned))
        .collect();
    if let Some(id) = game["predefined"].as_str().and_then(practitioner_relic) {
        mode_relics.push(id.to_owned());
    }
    let mut events = Vec::new();
    if !mode_relics.is_empty() {
        events.push((
            "GAME_INIT_MODE_RELIC",
            "initModeRelic",
            json!({"items":mode_relics}),
        ));
    }
    if let Some(character) = practitioner {
        events.push((
            "GAME_INIT_TEAM",
            "initTeam",
            json!({
                "chars":[{"charId":character["charId"],"tmplId":null,
                    "uniEquipIdOfChar":character["currentEquip"],"type":"MONTHLY"}],
                "team":game["predefined"],
            }),
        ));
        crate::ext::ext_set(state, PRACTITIONER, character)?;
    }
    let bands = pending_band_items(state, pkg, detail, init, game);
    if bands.as_object().is_none_or(Map::is_empty) {
        return Err(RuleError::internal("黑流树海没有可选分队"));
    }
    events.push(("GAME_INIT_RELIC", "initRelic", json!({"items":bands})));
    let gifts = init_gift_items(pkg, THEME, &legacy);
    if !gifts.is_empty() {
        events.push(("GAME_INIT_GIFT", "initGift", json!({"items":gifts})));
    }
    let run_seed = run_seed(state, &json!({"game":game}));
    crate::ext::ext_set(state, RUN_SEED, json!(format!("{run_seed:016x}")))?;
    if support {
        let mut choices = startbuff_choices(pkg, THEME, detail, run_seed as i64, pool_config);
        let extra = scrap::apply_legacy_choices(pkg, &legacy, &mut choices, detail);
        if choices.as_object().is_some_and(|rows| !rows.is_empty()) {
            let mut scene = json!({"id":startbuff_scene(THEME),"choices":choices});
            if extra > 0 {
                scene["chance"] = json!(1 + extra);
                events.push((
                    "GAME_INIT_SUPPORT_MULTI",
                    "initSupportMulti",
                    json!({"scene":scene}),
                ));
            } else {
                events.push(("GAME_INIT_SUPPORT", "initSupport", json!({"scene":scene})));
            }
        }
    }
    let random = !normal || random_group_unlocked(state);
    let groups: Vec<_> = vec_strings(init, "InitialRecruitGroup")
        .into_iter()
        .filter(|id| random || id != RANDOM_GROUP)
        .collect();
    if groups.is_empty() {
        return Err(RuleError::internal("黑流树海没有可选初始招募组合"));
    }
    events.push((
        "GAME_INIT_RECRUIT_SET",
        "initRecruitSet",
        json!({"option":groups}),
    ));
    events.push((
        "GAME_INIT_RECRUIT",
        "initRecruit",
        json!({"tickets":[],"showChar":[],"team":null}),
    ));
    let total = events.len();
    Ok(events
        .into_iter()
        .enumerate()
        .map(|(index, (kind, field, mut content))| {
            content["step"] = json!([index + 1, total]);
            pending_event(kind, index as i64 + 1, json!({(field):content}))
        })
        .collect())
}

pub(in crate::rlv2) fn choose_support(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    mut current: Value,
    choice: &str,
    now: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Result<SelectChoiceOutcome, RuleError> {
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
        "choice_ro6_startbuff_3" => {
            if player["property"]["gold"].as_i64().unwrap_or(0) < 6 {
                return Err(RuleError::bad_request("源石锭不足"));
            }
            add_property_i64(&mut player, "gold", -6);
        }
        "choice_ro6_startbuff_4" => {
            if player["property"]["hp"]["max"].as_i64().unwrap_or(0) <= 2 {
                return Err(RuleError::bad_request("目标生命上限不足"));
            }
            add_hp(&mut player, "max", -2);
            clamp_hp_current(&mut player);
        }
        "choice_ro6_startbuff_6" => {
            if current["module"]["scrap"]["limit"].as_i64().unwrap_or(0) < 1 {
                return Err(RuleError::bad_request("零件箱容量不足"));
            }
            pushes.extend(scrap::adjust_limit(&mut current, -1)?);
        }
        _ => {}
    }

    let draw_seed = run_seed(state, &current) as i64;
    let item = match choice {
        "choice_ro6_startbuff_2" => Some(("rogue_6_gold".into(), 8)),
        "choice_ro6_startbuff_3" => Some(("rogue_6_max_weight".into(), 2)),
        "choice_ro6_startbuff_5" => {
            scrap::draw_scrap_pool(state, pkg, "pool_scrap_3", draw_seed, choice).map(|id| (id, 1))
        }
        "choice_ro6_startbuff_1" | "choice_ro6_startbuff_4" | "choice_ro6_startbuff_6" => {
            let selected = if let Some(config) = pool_config {
                let pool = blackstream_relics::pool(state, detail, &current, choice);
                let mut rng = SeededRng::new(seed(draw_seed, THEME, choice));
                blackstream_relics::pool_indices(state, &mut rng, &pool, detail, choice, 1, Some(config))
                    .first()
                    .map(|&index| pool[index].clone())
            } else {
                blackstream_relics::draw(state, detail, &current, choice, draw_seed, choice, 1)
                    .pop()
            };
            selected
                .or_else(|| blackstream_relics::fallback(&current))
                .map(|id| (id, 1))
        }
        _ => scrap::row(detail, "Choices", choice).and_then(|row| {
            let id = row.table("DisplayData")?.str("ItemId")?;
            id.starts_with("rogue_6_start_").then(|| (id.to_owned(), 1))
        }),
    };
    let (id, count) = item.ok_or_else(|| RuleError::internal("黑流树海开局支援奖励缺失"))?;
    let id = blackstream_difficulty::relic_variant(pkg, &current, &id)
        .map(str::to_owned)
        .unwrap_or(id);
    let reward = json!({"id":id,"count":count});
    pushes.extend(grant_reward_item(
        state,
        pkg,
        THEME,
        detail,
        &mut player,
        &mut current,
        &reward,
        now,
    )?);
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
    pkg: &Package,
    now: i64,
    select: &str,
) -> Result<(), RuleError> {
    let mut current = state.get(&["rlv2", "current"]).ok_or_else(out_of_order)?;
    let mut player = current["player"].clone();
    let pending = player["pending"].as_array_mut().ok_or_else(out_of_order)?;
    let Some(index) = pending
        .iter()
        .position(|event| event["type"] == "GAME_INIT_RELIC")
    else {
        return Ok(());
    };
    if index != 0 {
        return Err(out_of_order());
    }
    let Some(id) = crate::rlv2::opening::resolve_initial_relic(&pending[index], select)
        .and_then(|(_, relic)| relic["id"].as_str())
        .filter(|id| !id.is_empty())
    else {
        return Ok(());
    };
    let id = id.to_owned();
    pending.remove(index);

    let mut candidate = state.fork();
    add_inventory_relic(&mut current, &id, now);
    training_effects::apply_band(&mut candidate, pkg, THEME, &id, &mut current["troop"])?;
    scrap::apply_band(&mut candidate, pkg, &mut current, &id, now)?;
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
    for buff in relic_buffs(pkg, THEME, &id).unwrap_or_default() {
        match buff.key.as_str() {
            "level_limitation_up" => {
                add_property_i64(&mut player, "maxLevel", buff.num("up").unwrap_or(0.) as i64);
            }
            "item_cover_set" if buff.text("id").as_deref() == Some("rogue_6_hp") => {
                let hp = buff.num("count").unwrap_or(1.) as i64;
                player["property"]["hp"] = json!({"current":hp,"max":hp});
            }
            "immediate_reward" => {
                let (Some(reward), Some(amount)) = (buff.text("id"), buff.num("count")) else {
                    continue;
                };
                if reward != "rogue_6_max_weight"
                    && !reward.starts_with("pool_scrap_")
                    && scrap::kind(pkg, &reward).is_none()
                {
                    blackstream_relics::grant_effect(
                        &mut candidate,
                        pkg,
                        &detail,
                        &mut current,
                        &mut player,
                        &reward,
                        amount as i64,
                        now,
                        &format!("band|{id}|{reward}"),
                    )?;
                }
            }
            _ => {}
        }
    }
    save(&mut candidate, &mut current, player, false)?;
    *state = candidate;
    Ok(())
}

pub(in crate::rlv2) fn finish_event(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let mut candidate = state.fork();
    let mut current = candidate
        .get(&["rlv2", "current"])
        .ok_or_else(out_of_order)?;
    let mut player = current["player"].clone();
    if player["state"].as_str() != Some("INIT") {
        return Err(out_of_order());
    }
    let pending = player["pending"].as_array().ok_or_else(out_of_order)?;
    let head = pending.first().ok_or_else(out_of_order)?;
    let kind = head["type"].as_str().unwrap_or_default();
    let pushes = match kind {
        "GAME_INIT_TEAM" => {
            let character =
                crate::ext::ext_get(&mut candidate, PRACTITIONER).ok_or_else(out_of_order)?;
            current["troop"]["chars"]["1"] = character;
            crate::ext::ext_remove(&mut candidate, PRACTITIONER)?;
            player["pending"]
                .as_array_mut()
                .expect("validated opening pending")
                .remove(0);
            save(&mut candidate, &mut current, player, false)?;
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
            let detail = pkg
                .record(RLV2_TABLE, RLV2_DETAILS, THEME)
                .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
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
                pushes.extend(grant_reward_item(
                    &mut candidate,
                    pkg,
                    THEME,
                    &detail,
                    &mut player,
                    &mut current,
                    item,
                    now,
                )?);
                if failure_recording
                    && !blackstream_relics::instances(&current).any(|(_, relic)| {
                        relic["id"].as_str() == Some(FAILURE_RECORDING)
                            && relic["count"].as_i64().is_some_and(|count| count > 0)
                    })
                {
                    // 没有实际写入时保留此步骤，不能把展示当成已发放。
                    return Err(RuleError::internal("特勤任务影像未能写入本局藏品栏"));
                }
            }
            save(&mut candidate, &mut current, player, false)?;
            pushes
        }
        "GAME_INIT_RECRUIT" | "RECRUIT" if initial_tickets_processed(pending, &current) => {
            enter_first_floor(&mut candidate, pkg, &mut current, player, now)?
        }
        _ => return Err(out_of_order()),
    };
    *state = candidate;
    Ok(pushes)
}

pub(in crate::rlv2) fn initial_tickets_processed(pending: &[Value], current: &Value) -> bool {
    let Some(tickets) = pending
        .iter()
        .find_map(|event| event.pointer("/content/initRecruit/tickets"))
        .and_then(Value::as_array)
        .filter(|tickets| !tickets.is_empty())
    else {
        return false;
    };
    let resolved = |id: &Value| {
        id.as_str().is_some_and(|id| {
            matches!(
                current["inventory"]["recruit"][id]["state"].as_i64(),
                Some(2 | 3)
            )
        })
    };
    tickets.iter().all(resolved)
        && pending.iter().all(|event| match event["type"].as_str() {
            Some("GAME_INIT_RECRUIT") => true,
            Some("RECRUIT") => event
                .pointer("/content/recruit/ticket")
                .is_some_and(resolved),
            _ => false,
        })
}

fn enter_first_floor(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    mut player: Value,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let map_seed = run_seed(state, current);
    let unlocked = development::run_unlocked(state);
    let extra_ap = i64::from(buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_37"))
        + i64::from(current["game"]["mode"].as_str() == Some("MONTH_TEAM"));
    let mut pushes = Vec::new();
    let cursor = blackstream_mechanics::enter_floor(
        state, pkg, current, 1, now, map_seed, extra_ap, false, false, &mut pushes,
    )?;
    let zone = cursor["zone"].as_i64().ok_or_else(out_of_order)?;
    player["state"] = json!("WAIT_MOVE");
    player["pending"] = json!([]);
    player["trace"] = json!([cursor]);
    player["cursor"] = cursor;
    training_effects::first_floor(state, pkg, current)?;
    pushes.extend(
        blackstream_relics::triggers::enter_floor(state, pkg, current, &mut player, "zone_1", now)?,
    );
    blackstream_bands::on_enter_floor(state, pkg, current, &mut player, zone, false, now)?;
    pushes.extend(scrap::grant_floor_scrap(state, pkg, current, zone, now)?);
    crate::ext::ext_remove(state, OPENING_LEGACY)?;
    crate::ext::ext_set_i64(state, &["rlv2", "run", "exploring"], 1)?;

    let start = &player["cursor"]["position"];
    let mut adjacent: Vec<_> = current["map"]["zones"][zone.to_string()]["nodes"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, node)| {
            let pos = &node["pos"];
            (pos["x"] == start["x"] && pos["y"] != start["y"]).then_some(id.clone())
        })
        .collect();
    adjacent.sort_unstable_by(|a, b| b.cmp(a));
    if !adjacent.is_empty() {
        pushes.push(json!({"path":"rlv2NodeChange","payload":{"nodeList":adjacent}}));
    }
    save(state, current, player, true)?;
    Ok(pushes)
}

fn save(
    state: &mut PlayerState,
    current: &mut Value,
    player: Value,
    map: bool,
) -> Result<(), RuleError> {
    for section in ["inventory", "troop", "module", "record", "buff"] {
        state.set_value(&["rlv2", "current", section], current[section].take())?;
    }
    if map {
        state.set_value(&["rlv2", "current", "map"], current["map"].take())?;
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(())
}
