use super::exploration::{clear_rlv2_truth, set_vision_value, vision_max, vision_value};
use super::*;

mod prepare_policy;

/// createGame：整体覆盖 current 八节，随后生成开局 pending 事件链；返回 pushMessage 列表。
pub fn create_game(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    args: &CreateGameArgs,
    map_config: Option<&crate::rlv2::map::RunMapConfig>,
    pool_config: Option<&RunPoolConfig>,
) -> Result<Vec<Value>, RuleError> {
    let mut candidate = state.fork();
    let pushes = create_game_inner(&mut candidate, pkg, now, args, map_config, pool_config)?;
    *state = candidate;
    Ok(pushes)
}

fn create_game_inner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    args: &CreateGameArgs,
    map_config: Option<&crate::rlv2::map::RunMapConfig>,
    pool_config: Option<&RunPoolConfig>,
) -> Result<Vec<Value>, RuleError> {
    let theme = args.theme.as_str();
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let map_snapshot = map_config
        .map(|config| {
            config.validate(theme)?;
            serde_json::to_value(config).map_err(|err| RuleError::internal(err.to_string()))
        })
        .transpose()?;
    let pool_snapshot = pool_config
        .filter(|config| !config.is_empty())
        .map(|config| {
            config.validate(theme)?;
            serde_json::to_value(config).map_err(|err| RuleError::internal(err.to_string()))
        })
        .transpose()?;
    let requested_mode = normalize_mode_name(args.mode.as_str())
        .ok_or_else(|| RuleError::bad_request(format!("未知集成战略模式：{}", args.mode)))?;
    let mut mode = requested_mode;
    if !matches!(theme, "rogue_1" | "rogue_2" | "rogue_3" | super::sarkaz_mechanics::THEME | "rogue_5" | "rogue_6") && mode == "CHALLENGE"
        && find_init_row(
            &detail,
            mode,
            args.mode_grade,
            args.predefined_id.as_deref(),
        )
        .is_none()
    {
        mode = "NORMAL";
    }
    let Some(init) = find_init_row(
        &detail,
        mode,
        args.mode_grade,
        args.predefined_id.as_deref(),
    ) else {
        return Err(RuleError::bad_request(format!(
            "未知集成战略难度：{}/{}",
            args.mode, args.mode_grade
        )));
    };
    if theme == "rogue_1" {
        super::phantom_opening::check_entry(state, pkg, &detail, args, mode, now)?;
    }
    let mut practitioner = if theme == "rogue_6" {
        super::blackstream_opening::check_entry(state, pkg, &detail, args, mode, now)?
    } else if theme == "rogue_2" {
        super::caerula_modes::check_entry(state, pkg, &detail, mode, args.predefined_id.as_deref(), args.mode_grade, now)?
    } else if theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_progress::check_entry(state, pkg, &detail, args, mode, now)?;
        super::sarkaz_mechanics::narrator(pkg, &detail, args.predefined_id.as_deref(), mode, now)?
    } else if theme == "rogue_5" {
        super::jiyuan_progress::check_entry(state, pkg, &detail, args, mode, now)?
    } else {
        if theme == "rogue_3" {
            super::sami_progress::check_entry(state, pkg, &detail, args, mode, now)?;
        }
        None
    };
    let previous = (!matches!(theme, "rogue_1" | "rogue_2" | super::sarkaz_mechanics::THEME | "rogue_6"))
        .then(|| state.get(&["rlv2", "current", "player", "property"]))
        .flatten();
    ensure_outer_theme(state, pkg, theme, &detail, &init)?;
    if theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_progress::initialise_outer(state, pkg, &detail, now)?;
    }
    if theme == "rogue_2" {
        super::caerula_progress::check_entry(state, &detail, mode, args.mode_grade, now)?;
    }
    if theme == "rogue_3" {
        super::sami_progress::sync(state, pkg, now)?;
    }
    if theme == "rogue_6" && mode == "NORMAL" {
        super::monthly::initialise_missions(state, pkg, now)?;
        super::blackstream_progress::sync(state, pkg, now)?;
    }
    if theme == "rogue_5" && mode == "NORMAL" {
        super::monthly::initialise_theme_missions(state, pkg, theme, now)?;
    }

    // 官方 createGame 会把 outer.record.last 刷成本次开局时间（抓包 outer 的 record 就是
    // 唯一的「必带」节之一）。
    state.set_value(&["rlv2", "outer", theme, "record", "last"], json!(now))?;
    let mut game = Map::new();
    game.insert("mode".into(), json!(mode));
    game.insert(
        "predefined".into(),
        match args.predefined_id.as_deref() {
            Some(id) if !id.is_empty() => json!(id),
            _ => Value::Null,
        },
    );
    game.insert("theme".into(), json!(theme));
    game.insert("start".into(), json!(now));
    game.insert("modeGrade".into(), json!(args.mode_grade));
    game.insert(
        "equivalentGrade".into(),
        json!(if theme == "rogue_1" && matches!(mode, "MONTH_TEAM" | "CHALLENGE") {
            2
        } else {
            equivalent_grade(&detail, mode, args.mode_grade)
        }),
    );
    if let Some(activity) = args.activity_id.as_deref().filter(|a| !a.is_empty()) {
        game.insert("activity".into(), json!(activity));
    }

    clear_rlv2_truth(state)?;
    crate::ext::ext_remove(state, &["rlv2", "run"])?;
    if theme == "rogue_6" && args.blackstream_pool_revision == BlackstreamPoolRevision::RarityV1 {
        crate::ext::ext_set(state, blackstream::reward_pools::REVISION, json!(args.blackstream_pool_revision))?;
    }
    let mut game = Value::Object(game);
    let pending = if theme == "rogue_6" {
        super::blackstream_opening::prepare(state, pkg, &detail, &init, &mut game, pool_config, practitioner.take())?
    } else if theme == "rogue_1" {
        super::phantom_opening::prepare(state, pkg, &detail, &init, &mut game, now, pool_config)?
    } else {
        let (pending, outer) = legacy_opening_pending(
            state, pkg, theme, mode, &detail, &init, now, pool_config, practitioner.as_ref(),
        );
        game["outer"] = outer;
        pending
    };
    if let Some(character) = practitioner {
        crate::ext::ext_set(state, &["rlv2", "run", "mappedCharacter"], character)?;
    }
    let mut initial_events = pending.len() as i64;
    let mut player = json!({
        "state": "INIT",
        "property": init_property(&init, previous.as_ref()),
        "cursor": { "zone": 0, "position": null },
        "trace": [],
        "pending": pending,
        "status": { "bankPut": 0 },
        "toEnding": default_ending(theme),
        "chgEnding": false,
    });

    let unlocked = state.get(&["rlv2", "outer", theme, "buff", "unlocked"]);
    if theme == "rogue_1" && mode == "CHALLENGE" {
        if let Some(mission) = super::phantom_opening::opening_mission(&detail, args.predefined_id.as_deref().unwrap_or_default()) {
            player["innerMission"] = mission;
        }
    }
    if theme == "rogue_2" {
        if let Some(mission) = super::caerula_modes::opening_mission(&detail, mode, args.predefined_id.as_deref().unwrap_or_default()) {
            player["innerMission"] = mission;
        }
    }
    if theme == "rogue_6" {
        player["property"]["hpShowState"] = json!("NORMAL");
        super::development::apply_initial(pkg, unlocked.as_ref(), &mut player);
    } else {
        player["hpShowState"] = json!("NORMAL");
        if theme == "rogue_1" {
            if player["property"]["hp"]["max"] == 0 {
                player["property"]["hp"]["max"] = player["property"]["hp"]["current"].clone();
            }
            if matches!(mode, "NORMAL" | "EASY") {
                super::development::apply_phantom_initial(pkg, unlocked.as_ref(), &mut player);
            }
        }
    }
    if theme == "rogue_5" {
        super::development::apply_jiyuan_initial(pkg, unlocked.as_ref(), &mut player);
    }
    if theme == "rogue_3" {
        super::sami_progress::prepare(state, pkg, &game, &mut player)?;
    }
    let mut current = json!({
        "player": player,
        "map": { "zones": {} },
        "troop": {
            "chars": {},
            "expedition": [],
            "expeditionDetails": {},
            "expeditionReturn": null,
            "hasExpeditionReturn": false,
        },
        "inventory": {
            "relic": {},
            "recruit": {},
            "trap": null,
            "consumable": {},
            "exploreTool": {},
        },
        "game": game,
        "buff": { "tmpHP": 0, "capsule": null, "squadBuff": [] },
        "record": { "brief": null },
        "module": module_state(
            pkg,
            theme,
            mode,
            args.mode_grade,
            args.predefined_id.as_deref(),
            unlocked.as_ref(),
        ),
    });
    if theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_mechanics::initialise(state, pkg, &mut current, unlocked.as_ref(), now)?;
        super::sarkaz_mechanics::start_exchange_score(state, pkg, &current)?;
        super::sarkaz_challenge::initialise(&mut current);
    }
    if matches!(theme, "rogue_5" | "rogue_6") {
        current["inventory"]["stashRecruit"] = json!([]);
        current["inventory"]["stashRecruitLimit"] = json!(super::training_effects::stash_limit(&detail, theme, &current["inventory"], 0));
    }
    if theme == "rogue_5" {
        let kits = super::development::jiyuan_value(pkg, unlocked.as_ref(), "display_divinationkit");
        consumable_add(&mut current, "rogue_5_divinationkit", kits);
    }
    super::training_effects::snapshot(state, pkg, theme)?;
    if theme == "rogue_6" {
        let relics = super::blackstream_relic_archive::unlock_snapshot(state, pkg, now);
        crate::ext::ext_set(state, super::blackstream_relics::UNLOCKS, json!(relics))?;
        crate::ext::ext_set(state, &["rlv2", "run", "lifeGame"], unlocked.clone().unwrap_or_else(|| json!({})))?;
        scrap::initialise(
            state,
            pkg,
            &mut current,
            &detail,
            mode,
            args.mode_grade,
            now,
        )?;
    }
    let mut pushes = if theme == "rogue_2" {
        let mut pushes = super::caerula_progress::opening(state, pkg, &mut current, &init, unlocked.as_ref(), now)?;
        pushes.extend(super::caerula_modes::opening_virtues(state, pkg, &detail, &mut current, now, pool_config)?);
        pushes
    } else {
        Vec::new()
    };
    if theme == "rogue_3" {
        super::sami_modes::prepare_run(state, pkg, &detail, &init, &mut current, now)?;
        initial_events = current["player"]["pending"].as_array().map_or(0, |events| events.len() as i64);
    }
    state.set_value(&["rlv2", "current"], current)?;
    if theme == "rogue_5" {
        super::jiyuan_progress::update_challenge(state, pkg)?;
    }
    super::sarkaz_challenge::update(state, pkg)?;
    if let Some(snapshot) = map_snapshot {
        crate::ext::ext_set(state, &["rlv2", "run", "mapConfigV1"], snapshot)?;
    }
    if let Some(snapshot) = pool_snapshot {
        crate::ext::ext_set(state, &["rlv2", "run", "poolConfigV1"], snapshot)?;
    }
    // pending e_N 是全局事件计数：新局从开局事件数开始（官服 e_6 即 6 个开局事件之后的第一个）。
    set_event_seq(state, initial_events)?;

    // 官方 createGame 不写 pinned（pinned 只在客户端换主题时置位），这里不动它。
    if theme == "rogue_6" {
        pushes.push(json!({ "path": "rlv2ScrapLimit", "payload": {} }));
    }
    Ok(pushes)
}

fn legacy_opening_pending(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    mode: &str,
    detail: &Record<'_>,
    init: &Record<'_>,
    now: i64,
    pool_config: Option<&RunPoolConfig>,
    mapped_character: Option<&Value>,
) -> (Vec<Value>, Value) {
    let record = state
        .get(&["rlv2", "outer", theme, "record"])
        .unwrap_or(Value::Null);
    let predefined = init.str("PredefinedId").unwrap_or_default();
    let special = matches!(theme, "rogue_2" | super::sarkaz_mechanics::THEME | "rogue_5") && matches!(mode, "MONTH_TEAM" | "CHALLENGE");
    let support = !special && if theme == "rogue_2" {
        super::caerula_progress::support_available(state, &record)
    } else {
        has_reached_zone3(&record)
    };
    let legacy: Vec<String> = (!special).then_some(&record).and_then(|record| record
        .get("legacy")
        .and_then(Value::as_array))
        .map(|rows| {
            rows.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let gift_items = init_gift_items(pkg, theme, &legacy);
    let support_choices = startbuff_choices(pkg, theme, detail, now, pool_config);
    let explore_tool_items = challenge_explore_tool_items(detail, mode);
    let mode_relics = match theme {
        "rogue_2" if special => super::caerula_modes::opening_relics(mode, predefined),
        super::sarkaz_mechanics::THEME if special => super::sarkaz_progress::opening_relics(mode, predefined),
        "rogue_5" if special => super::jiyuan_progress::opening_relics(mode, predefined),
        _ => &[],
    };
    let mut total_step =
        3i64 + i64::from(!mode_relics.is_empty()) + i64::from(mapped_character.is_some());
    if !gift_items.is_empty() {
        total_step += 1;
    }
    if support {
        total_step += 1;
    }
    if explore_tool_items.is_some() {
        total_step += 1;
    }
    let mut pending: Vec<Value> = Vec::new();
    let mut step = 1i64;
    if !mode_relics.is_empty() {
        pending.push(pending_event(
            "GAME_INIT_MODE_RELIC",
            step,
            json!({"initModeRelic":{"step":[step,total_step],"items":mode_relics}}),
        ));
        step += 1;
    }
    if let Some(character) = mapped_character {
        let team = if theme == "rogue_2" {
            let mut team = super::caerula_modes::opening_team(character, predefined);
            team["step"] = json!([step,total_step]);
            team
        } else if theme == "rogue_5" {
            let mut team = super::jiyuan_progress::opening_team(character, predefined);
            team["step"] = json!([step,total_step]);
            team
        } else { json!({
            "step": [step, total_step],
            "team": predefined,
            "chars": [{
                "charId": character["charId"],
                "tmplId": character["currentTmpl"],
                "uniEquipIdOfChar": character["currentEquip"],
                "type": "MONTHLY",
            }],
        }) };
        pending.push(pending_event("GAME_INIT_TEAM", step, json!({"initTeam": team})));
        step += 1;
    }
    pending.push(pending_event(
        "GAME_INIT_RELIC",
        step,
        json!({
            "initRelic": {
                "step": [step, total_step],
                "items": if special && theme != "rogue_2" {
                    Value::Object(vec_strings(init, "InitialBandRelic").into_iter().enumerate()
                        .map(|(index, id)| (index.to_string(), json!({"id":id,"count":1}))).collect())
                } else {
                    init_relic_items(state, pkg, theme, detail, init, mode)
                },
            }
        }),
    ));
    step += 1;
    if !gift_items.is_empty() {
        pending.push(pending_event(
            "GAME_INIT_GIFT",
            step,
            json!({ "initGift": { "step": [step, total_step], "items": gift_items } }),
        ));
        step += 1;
    }
    if support {
        pending.push(pending_event(
            "GAME_INIT_SUPPORT",
            step,
            json!({
                "initSupport": {
                    "step": [step, total_step],
                    "scene": {
                        "id": startbuff_scene(theme),
                        "choices": support_choices,
                    }
                }
            }),
        ));
        step += 1;
    }
    let mut recruit_options = vec_strings(init, "InitialRecruitGroup");
    if theme == "rogue_2" && !special
        && state.get_i64(&["rlv2", "outer", theme, "collect", "recruitSet", "recruit_group_random", "state"]) != Some(1)
    {
        recruit_options.retain(|id| id != "recruit_group_random");
    }
    pending.push(pending_event(
        "GAME_INIT_RECRUIT_SET",
        step,
        json!({
            "initRecruitSet": {
                "step": [step, total_step],
                "option": recruit_options,
            }
        }),
    ));
    step += 1;
    pending.push(pending_event(
        "GAME_INIT_RECRUIT",
        step,
        json!({
            "initRecruit": {
                "step": [step, total_step],
                "tickets": [],
                "showChar": [],
                "team": special.then_some(predefined),
            }
        }),
    ));
    step += 1;
    if let Some(items) = explore_tool_items {
        pending.push(pending_event(
            "GAME_INIT_EXPLORE_TOOL",
            step,
            json!({
                "initExploreTool": {
                    "step": [step, total_step],
                    "items": items,
                }
            }),
        ));
    }

    let outer = if legacy.is_empty() {
        json!({ "support": support })
    } else {
        json!({ "support": support, "legacy": legacy })
    };
    (pending, outer)
}

/// 选择开局分队（GAME_INIT_RELIC 事件）。无 pending / 非法 select 时静默 no-op
/// （官方：chooseInitialRelic 非法 select 不报错）。
pub fn choose_initial_relic(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    select: &str,
) -> Result<(), RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    if theme == "rogue_6" {
        return super::blackstream_opening::choose_band(state, pkg, now, select);
    }
    let pool_config = active_pool_config(state, &theme)?;
    let Some(mut player) = state.get(&["rlv2", "current", "player"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(event_index) = pending
        .iter()
        .position(|e| e.get("type").and_then(Value::as_str) == Some("GAME_INIT_RELIC"))
    else {
        return Ok(());
    };
    if theme == "rogue_1" && event_index != 0 {
        return Err(RuleError::bad_request("请先完成当前古堡开局步骤"));
    }
    if matches!(theme.as_str(), "rogue_2" | "rogue_3") && event_index != 0 {
        return Ok(());
    }
    let Some((key, relic)) = super::opening::resolve_initial_relic(&pending[event_index], select) else {
        return Ok(());
    };
    let relic_id = relic
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if relic_id.is_empty() {
        return Ok(());
    }
    let count = relic.get("count").and_then(Value::as_i64).unwrap_or(1);
    // 岁影回音（rogue_5_band_23）实际授予 ^bandId_\d+$ 组合变体之一；内容包里有变体才替换。
    let granted_id = pick_band_grant(pkg, &theme, &relic_id, now, key, pool_config.as_ref());

    let mut inventory = state
        .get(&["rlv2", "current", "inventory"])
        .unwrap_or_else(|| json!({ "relic": {}, "recruit": {} }));
    let mut relic_map = inventory
        .get("relic")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let index = next_slot_index(relic_map.keys(), "r_", 0);
    relic_map.insert(
        index.clone(),
        json!({ "index": index, "id": granted_id, "count": count, "ts": now }),
    );
    if let Some(obj) = inventory.as_object_mut() {
        obj.insert("relic".into(), Value::Object(relic_map));
    }

    let mut troop = state.get(&["rlv2", "current", "troop"]).unwrap_or_else(|| json!({"chars":{}}));
    if theme != super::sarkaz_mechanics::THEME {
        super::training_effects::apply_band(state, pkg, &theme, &granted_id, &mut troop)?;
    }

    // 分队效果里能直接落 current 的三类：set_dice / level_limitation_up / immediate_reward。
    // recruit_cost、upgrade_cost、battle_extra_reward 等属对局内 buff 注册表（切片 173+）。
    let mut property = player.get("property").cloned().unwrap_or_else(|| json!({}));
    let mut module = state
        .get(&["rlv2", "current", "module"])
        .unwrap_or_else(|| json!({}));
    if let Some(buffs) = relic_buffs(pkg, &theme, &granted_id) {
        for buff in buffs {
            match buff.key.as_str() {
                "set_dice" => {
                    if let Some(id) = buff.text("id") {
                        let mut dice = module
                            .get("dice")
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        dice.insert("id".into(), json!(id));
                        if !dice.contains_key("count") {
                            dice.insert("count".into(), json!(1));
                        }
                        if let Some(obj) = module.as_object_mut() {
                            obj.insert("dice".into(), Value::Object(dice));
                        }
                    }
                }
                "level_limitation_up" => {
                    // 内容包 blackboard 键是 up（不是 delta）。
                    let up = buff.num("up").unwrap_or(0.0) as i64;
                    let cur = property
                        .get("maxLevel")
                        .and_then(Value::as_i64)
                        .unwrap_or(10);
                    if let Some(obj) = property.as_object_mut() {
                        obj.insert("maxLevel".into(), json!(cur + up));
                    }
                }
                "item_cover_set"
                    if theme == "rogue_1" && buff.text("id").as_deref() == Some("rogue_1_hp") => {
                    let hp = buff.num("count").unwrap_or(1.0) as i64;
                    property["hp"] = json!({"current":hp,"max":hp});
                }
                "item_cover_set"
                    if theme == "rogue_2" && buff.text("id").as_deref() == Some("rogue_2_hp") => {
                    property["hp"]["current"] = json!(buff.num("count").unwrap_or(1.0) as i64);
                }
                "item_cover_set"
                    if theme == "rogue_3" && buff.text("id").as_deref() == Some("rogue_3_hp") => {
                    property["hp"]["current"] = json!(buff.num("count").unwrap_or(1.0) as i64);
                }
                "immediate_reward" if theme != super::sarkaz_mechanics::THEME => {
                    let (Some(id), Some(amount)) = (buff.text("id"), buff.num("count")) else {
                        continue;
                    };
                    if theme == "rogue_5" && id.ends_with("_stash_recruit_limit") {
                        if let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) {
                            super::training_effects::adjust_stash(&detail, &mut inventory, amount as i64);
                        }
                    } else if id.ends_with("_vision") {
                        // 抗干扰指数（分队开局 vision=3，官方 1045/1651 抓包）。
                        let max = if theme == "rogue_3" {
                            Some(super::sami_chaos::effective_vision_max(pkg, &inventory))
                        } else {
                            vision_max(pkg, &theme)
                        };
                        let value = vision_value(&module).saturating_add(amount as i64);
                        set_vision_value(&mut module, value, max);
                    } else if theme == "rogue_2" && id == "rogue_2_hpmax" {
                        for key in ["max", "current"] {
                            let before = property["hp"][key].as_i64().unwrap_or(0);
                            property["hp"][key] = json!(before.saturating_add(amount as i64));
                        }
                    } else if theme == "rogue_2" && id == super::caerula_combat::SURVIVOR_CONTRACT {
                        if let Some(current) = state.get(&["rlv2", "current"]) {
                            super::caerula_modes::progress(pkg, &current, &mut player, "ITEM_GET", "RELIC", amount as i64);
                        }
                        let mut current = json!({"inventory":inventory});
                        add_inventory_relic(&mut current, &id, now);
                        super::caerula_combat::update_battle_layers(pkg, &mut current, None);
                        inventory = current["inventory"].take();
                    } else {
                        apply_resource_gain(&mut property, &id, amount as i64);
                    }
                }
                _ => {}
            }
        }
    }
    if theme == "rogue_3" && granted_id == "rogue_3_band_12" {
        let game = state.get(&["rlv2", "current", "game"]).unwrap_or_default();
        let slots = if game["predefined"].as_str() == Some("rogue_3_challenge_12") { 6 } else { 3 };
        let mut current = json!({"game":game,"player":player,"inventory":inventory,"module":module});
        for slot in 0..slots {
            if let Some(id) = super::sami_chaos::random_totem(&current, pkg, &format!("open-band-{slot}")) {
                super::battle_reward::gain_sami_totem(state, pkg, &mut current, &id, now)?;
            }
        }
        player = current["player"].take();
        inventory = current["inventory"].take();
        module = current["module"].take();
    }
    if let Some(obj) = player.as_object_mut() {
        obj.insert("property".into(), property);
        let rest: Vec<Value> = pending
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != event_index)
            .map(|(_, e)| e.clone())
            .collect();
        obj.insert("pending".into(), Value::Array(rest));
    }
    if theme == super::sarkaz_mechanics::THEME {
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme)
            .ok_or_else(|| RuleError::internal("缺少萨卡兹主题数据"))?;
        let mut current = super::sarkaz_mechanics::current(state)?;
        current["inventory"] = inventory;
        current["module"] = module;
        current["troop"] = troop;
        super::sarkaz_relics::on_gain(
            state, pkg, &detail, &mut current, &mut player, &granted_id, now,
        )?;
        current["player"] = player;
        return super::sarkaz_mechanics::write_current(state, current);
    }
    super::recruit_effects::freeze_caerula_tactical_upgrades(state, pkg, &granted_id)?;
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    state.set_value(&["rlv2", "current", "module"], module)?;
    state.set_value(&["rlv2", "current", "troop"], troop)?;
    Ok(())
}

/// 选择深入调查开局探索工具（GAME_INIT_EXPLORE_TOOL）。
///
/// `select` 是 pending `initExploreTool.items` 的字典键；选项快照是权威来源，
/// 选择时不重读内容包、不推进 eventSeq。无对局/无 pending/非法键均静默 no-op。
pub fn choose_initial_explore_tool(
    state: &mut PlayerState,
    now: i64,
    select: &str,
) -> Result<bool, RuleError> {
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(false);
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Ok(false);
    };
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(position) = pending.iter().position(|event| {
        event.get("type").and_then(Value::as_str) == Some("GAME_INIT_EXPLORE_TOOL")
    }) else {
        return Ok(false);
    };
    let Some((item_id, count)) = pending[position]
        .get("content")
        .and_then(|content| content.get("initExploreTool"))
        .and_then(|event| event.get("items"))
        .and_then(Value::as_object)
        .and_then(|items| items.get(select))
        .and_then(|item| {
            let id = item.get("id")?.as_str()?.to_string();
            let count = item.get("count").and_then(Value::as_i64).unwrap_or(1);
            Some((id, count))
        })
    else {
        return Ok(false);
    };
    pending.remove(position);
    player["pending"] = Value::Array(pending);
    if current["game"]["theme"].as_str() != Some("rogue_3")
        || player["cursor"]["zone"].as_i64().unwrap_or(0) > 0
    {
        player["state"] = json!("WAIT_MOVE");
    }
    current["player"] = player.clone();
    add_explore_tool(&mut current, &item_id, count, now);
    state.set_value(&["rlv2", "current", "player"], player)?;
    if let Some(inventory) = current.get("inventory").cloned() {
        state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    }
    if current["game"]["theme"].as_str() == Some("rogue_3") && current["game"]["mode"].as_str() == Some("CHALLENGE") {
        state.set_value(&["rlv2", "outer", "rogue_3", "challenge", "collect", "exploreTool", &item_id],
            json!({"state":2,"progress":null}))?;
    }
    Ok(true)
}

/// 准备阶段可直接取消，正式探索放弃时生成 GAME_SETTLE。
pub fn give_up_game(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<GiveUpOutcome, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Ok(GiveUpOutcome::NoRun);
    };
    // 请求可能在上一场战斗结算已入队后重发；不能把待领取的胜利改成放弃。
    if state
        .get(&["rlv2", "current", "player", "pending"])
        .as_ref()
        .and_then(Value::as_array)
        .is_some_and(|events| {
            events.iter().any(|event| event.get("type").and_then(Value::as_str) == Some("GAME_SETTLE"))
        })
    {
        return Ok(GiveUpOutcome::AlreadySettling);
    }
    let in_preparation =
        state.get_str(&["rlv2", "current", "player", "state"]).as_deref() == Some("INIT");
    // Keep older theme-specific opening cleanup separate. Audited historical
    // cancellation policies apply only to regular action, never to special modes.
    if in_preparation
        && (matches!(theme.as_str(), "rogue_1" | "rogue_3" | "rogue_6")
            || (state.get_str(&["rlv2", "current", "game", "mode"]).as_deref() == Some("NORMAL")
                && prepare_policy::can_cancel_normal(pkg, &theme)?))
    {
        if theme == "rogue_6" {
            super::blackstream_opening::abort(state)?;
        } else {
            crate::ext::ext_remove(state, &["rlv2", "run"])?;
            crate::rlv2::settle::clear_current(state)?;
        }
        return Ok(GiveUpOutcome::Cleared);
    }
    let summary = crate::rlv2::settle::build_summary(state, pkg, now, 0)?;
    let event_index = next_event_index(state)?;
    let event = summary.event(state, event_index);
    state.set_value(&["rlv2", "current", "player", "pending"], json!([event]))?;
    state.set_value(&["rlv2", "current", "player", "state"], json!("PENDING"))?;
    summary.save_brief(state)?;
    Ok(GiveUpOutcome::Cleared)
}

/// `/rlv2/setPinned`：设置或取消全局置顶主题。
///
/// `id=null`/空串取消置顶并写 JSON null；非空 id 必须是内容包已登记主题。
/// 该字段位于 `rlv2.pinned`，不依赖当前对局，也不修改 current/outer。
pub fn set_pinned(
    state: &mut PlayerState,
    pkg: &Package,
    id: Option<&str>,
) -> Result<bool, RuleError> {
    let target = match id {
        None | Some("") => Value::Null,
        Some(theme) => {
            if pkg.record(RLV2_TABLE, RLV2_DETAILS, theme).is_none() {
                return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
            }
            json!(theme)
        }
    };
    let before = state.get(&["rlv2", "pinned"]).unwrap_or(Value::Null);
    if before == target {
        return Ok(false);
    }
    state.set_value(&["rlv2", "pinned"], target)?;
    Ok(true)
}
