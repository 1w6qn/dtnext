use dtnext_rules_core::prelude::*;
use super::exploration::{clear_run_context, set_vision_value, vision_max, vision_value};
use super::*;


pub fn create_game(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    args: &CreateGameArgs,
    map_config: Option<&crate::rlv2::map::RunMapConfig>,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Vec<Value>> {
    state.try_update(|state| create_game_inner(state, pkg, now, args, map_config, pool_config))
}

fn create_game_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    args: &CreateGameArgs,
    map_config: Option<&crate::rlv2::map::RunMapConfig>,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Vec<Value>> {
    let theme = args.theme.as_str();
    let Some(detail) = pkg.rogue_detail(theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    RuleError::reject_if(!common::topic_open(state, pkg, theme, now), "集成战略尚未解锁或该主题尚未开放")?;
    let map_snapshot = map_config
        .map(|config| {
            config.validate(theme)?;
            serde_json::to_value(config).map_err(RuleError::from)
        })
        .transpose()?;
    let pool_snapshot = pool_config
        .filter(|config| !config.is_empty())
        .map(|config| {
            config.validate(theme)?;
            serde_json::to_value(config).map_err(RuleError::from)
        })
        .transpose()?;
    let requested_mode = normalize_mode_name(args.mode.as_str())
        .ok_or_else(|| RuleError::bad_request(format!("未知集成战略模式：{}", args.mode)))?;
    let mut mode = requested_mode;
    if !matches!(theme, "rogue_1" | "rogue_2" | "rogue_3" | super::rogue_4_mechanics::THEME | "rogue_5" | "rogue_6") && mode == "CHALLENGE"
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
        super::rogue_1_opening::check_entry(state, pkg, &detail, args, mode, now)?;
    }
    let mut practitioner = if theme == "rogue_6" {
        super::rogue_6_opening::check_entry(state, pkg, &detail, args, mode, now)?
    } else if theme == "rogue_2" {
        super::rogue_2_modes::check_entry(state, pkg, &detail, mode, args.predefined_id.as_deref(), args.mode_grade, now)?
    } else if theme == super::rogue_4_mechanics::THEME {
        super::rogue_4_progress::check_entry(state, pkg, &detail, args, mode, now)?;
        super::rogue_4_mechanics::narrator(pkg, &detail, args.predefined_id.as_deref(), mode, now)?
    } else if theme == "rogue_5" {
        if mode == "NORMAL" {
            super::development::require_rogue_5_settlement(pkg)?;
        }
        super::rogue_5_progress::check_entry(state, pkg, &detail, args, mode, now)?
    } else {
        if theme == "rogue_3" {
            super::rogue_3_progress::check_entry(state, pkg, &detail, args, mode, now)?;
        }
        None
    };
    let previous = (!matches!(theme, "rogue_1" | "rogue_2" | super::rogue_4_mechanics::THEME | "rogue_6"))
        .then(|| state.get(&["rlv2", "current", "player", "property"]))
        .flatten();
    ensure_outer_theme(state, pkg, theme, &detail, &init)?;
    if theme == super::rogue_4_mechanics::THEME {
        super::rogue_4_progress::initialise_outer(state, pkg, &detail, now)?;
    }
    if theme == "rogue_2" {
        super::rogue_2_progress::check_entry(state, pkg, &detail, mode, args.mode_grade, now)?;
    }
    if theme == "rogue_3" {
        super::rogue_3_progress::sync(state, pkg, now)?;
    }
    if theme == "rogue_6" && mode == "NORMAL" {
        super::monthly::initialise_missions(state, pkg, now)?;
        super::rogue_6_progress::sync(state, pkg, now)?;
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

    clear_run_context(state)?;
    let mut game = Value::Object(game);
    let pending = if theme == "rogue_6" {
        super::rogue_6_opening::prepare(state, pkg, &detail, &init, &mut game, pool_config, practitioner.take())?
    } else if theme == "rogue_1" {
        super::rogue_1_opening::prepare(state, pkg, &detail, &init, &mut game, now, pool_config)?
    } else {
        let (pending, outer) = legacy_opening_pending(
            state, pkg, theme, mode, &detail, &init, now, pool_config, practitioner.as_ref(),
        )?;
        game["outer"] = outer;
        pending
    };
    if let Some(character) = practitioner {
        crate::ext::ext_set(state, &["rlv2", "run", "mappedCharacter"], character)?;
    }
    let mut initial_events = pending.len() as i64;
    let mut player = json!({
        "state": "INIT",
        "property": init_property(&detail, &init, previous.as_ref())?,
        "cursor": { "zone": 0, "position": null },
        "trace": [],
        "pending": pending,
        "status": { "bankPut": 0 },
        "toEnding": default_ending(theme),
        "chgEnding": false,
    });

    let unlocked = state.get(&["rlv2", "outer", theme, "buff", "unlocked"]);
    if matches!(theme, "rogue_1" | "rogue_5") {
        let nodes = if theme == "rogue_1" && !matches!(mode, "NORMAL" | "EASY") {
            json!({})
        } else {
            unlocked.clone().unwrap_or_else(|| json!({}))
        };
        crate::ext::ext_set(state, &["rlv2", "run", "growth", theme], nodes)?;
    }
    if theme == "rogue_1" && mode == "CHALLENGE" {
        if let Some(mission) = super::rogue_1_opening::opening_mission(&detail, args.predefined_id.as_deref().unwrap_or_default()) {
            player["innerMission"] = mission;
        }
    }
    if theme == "rogue_2" {
        if let Some(mission) = super::rogue_2_modes::opening_mission(&detail, mode, args.predefined_id.as_deref().unwrap_or_default()) {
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
                super::development::apply_rogue_1_initial(pkg, unlocked.as_ref(), &mut player);
            }
        }
    }
    if theme == "rogue_5" {
        super::development::apply_rogue_5_initial(pkg, unlocked.as_ref(), &game, &mut player);
    }
    if theme == "rogue_3" {
        super::rogue_3_progress::prepare(state, pkg, &game, &mut player)?;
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
    if theme == super::rogue_4_mechanics::THEME {
        super::rogue_4_mechanics::initialise(state, pkg, &mut current, unlocked.as_ref(), now)?;
        super::rogue_4_challenge::initialise(&mut current);
    }
    super::settle::start_exchange_score(state, pkg, &current)?;
    if matches!(theme, "rogue_5" | "rogue_6") {
        current["inventory"]["stashRecruit"] = json!([]);
        let extra = super::development::effects::amount(
            pkg, theme, unlocked.as_ref(), super::development::effects::Effect::StashLimit, None,
        );
        current["inventory"]["stashRecruitLimit"] = json!(super::training_effects::initialise_stash(
            pkg, &detail, &current, extra,
        )?);
    }
    if theme == "rogue_5" {
        let kits = super::development::rogue_5_value(pkg, unlocked.as_ref(), "display_divinationkit");
        consumable_add(&mut current, "rogue_5_divinationkit", kits);
    }
    super::training_effects::snapshot(state, pkg, theme)?;
    if theme == "rogue_6" {
        let relics = super::rogue_6_relic_archive::unlock_snapshot(state, pkg, now)?;
        crate::ext::ext_set(state, super::rogue_6_relics::UNLOCKS, json!(relics))?;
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
        let mut pushes = super::rogue_2_progress::opening(state, pkg, &mut current, &init, unlocked.as_ref(), now)?;
        pushes.extend(super::rogue_2_modes::opening_virtues(state, pkg, &detail, &mut current, now, pool_config)?);
        pushes
    } else {
        Vec::new()
    };
    if theme == "rogue_3" {
        super::rogue_3_modes::prepare_run(state, pkg, &detail, &init, &mut current, now)?;
        initial_events = current["player"]["pending"].as_array().map_or(0, |events| events.len() as i64);
    }
    state.set_value(&["rlv2", "current"], current)?;
    if theme == "rogue_5" {
        super::rogue_5_progress::update_challenge(state, pkg)?;
    }
    super::rogue_4_challenge::update(state, pkg)?;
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
        pushes.push(push::scrap_limit());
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
) -> RuleResult<(Vec<Value>, Value)> {
    let record = state
        .get(&["rlv2", "outer", theme, "record"])
        .unwrap_or(Value::Null);
    let predefined = init.str("PredefinedId").unwrap_or_default();
    let special = matches!(theme, "rogue_2" | super::rogue_4_mechanics::THEME | "rogue_5") && matches!(mode, "MONTH_TEAM" | "CHALLENGE");
    let support = !special && if theme == "rogue_2" {
        super::rogue_2_progress::support_available(state, &record)
    } else {
        has_reached_zone3(&record)
    };
    let legacy: Vec<String> = (!special).then_some(&record).and_then(|record| record
        .field_array("legacy"))
        .map(|rows| {
            rows.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let gift_items = init_gift_items(pkg, theme, &legacy);
    let explore_tool_items = challenge_explore_tool_items(detail, mode);
    let mode_relics = match theme {
        "rogue_2" if special => super::rogue_2_modes::opening_relics(mode, predefined),
        super::rogue_4_mechanics::THEME if special => super::rogue_4_progress::opening_relics(mode, predefined),
        "rogue_5" if special => super::rogue_5_progress::opening_relics(mode, predefined),
        _ => &[],
    };
    let mut events = OpeningEvents::default();
    events.mode_relics(mode_relics);
    if let Some(character) = mapped_character {
        let template = match theme {
            "rogue_2" | "rogue_5" => &Value::Null,
            _ => &character["currentTmpl"],
        };
        events.push("GAME_INIT_TEAM", "initTeam", json!({
            "team": predefined,
            "chars": [{
                "charId": character["charId"],
                "tmplId": template,
                "uniEquipIdOfChar": character["currentEquip"],
                "type": "MONTHLY",
            }],
        }));
    }
    events.bands(if special && theme != "rogue_2" {
        band_options(vec_strings(init, "InitialBandRelic"))
    } else {
        init_relic_items(state, pkg, theme, detail, init, mode)
    });
    events.gifts(gift_items);
    if support {
        events.support(theme, startbuff_choices(pkg, theme, detail, now, pool_config)?, 0);
    }
    let random = theme != "rogue_2" || special
        || state.get_i64(&["rlv2", "outer", theme, "collect", "recruitSet", "recruit_group_random", "state"]) == Some(1);
    events.recruit(recruit_groups(init, random), special.then_some(predefined));
    if let Some(items) = explore_tool_items {
        events.push("GAME_INIT_EXPLORE_TOOL", "initExploreTool", json!({"items":items}));
    }

    let outer = if legacy.is_empty() {
        json!({ "support": support })
    } else {
        json!({ "support": support, "legacy": legacy })
    };
    Ok((events.finish(theme), outer))
}

pub fn choose_initial_relic(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    select: &str,
) -> RuleResult<Vec<Value>> {
    state.try_update(|draft| choose_initial_relic_inner(draft, pkg, now, select))
}

fn choose_initial_relic_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    select: &str,
) -> RuleResult<Vec<Value>> {
    let theme = common::require_playable_theme(state, pkg)?;
    if theme == "rogue_6" {
        return super::rogue_6_opening::choose_band(state, pkg, now, select);
    }
    let pool_config = active_pool_config(state, &theme)?;
    let mut player = common::require_player(state)?;
    let pending = common::pending_events(&player);
    let Some(event_index) = pending
        .iter()
        .position(|e| e.field_str("type") == Some("GAME_INIT_RELIC"))
    else {
        return Ok(Vec::new());
    };
    RuleError::reject_if(theme == "rogue_1" && event_index != 0, "请先完成当前古堡开局步骤")?;
    if matches!(theme.as_str(), "rogue_2" | "rogue_3") && event_index != 0 {
        return Ok(Vec::new());
    }
    let Some((key, relic)) = super::opening::resolve_initial_relic(&pending[event_index], select) else {
        return Ok(Vec::new());
    };
    let relic_id = relic.field_str("id")
        .unwrap_or_default()
        .to_string();
    if relic_id.is_empty() {
        return Ok(Vec::new());
    }
    let count = relic.field_i64("count").unwrap_or(1);
    // 岁影回音（rogue_5_band_23）实际授予 ^bandId_\d+$ 组合变体之一；内容包里有变体才替换。
    let granted_id = pick_band_grant(pkg, &theme, &relic_id, now, key, pool_config.as_ref());

    let mut inventory = state.run_part("inventory")
        .unwrap_or_else(|| json!({ "relic": {}, "recruit": {} }));
    let mut relic_map = inventory.field_object("relic")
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

    let mut troop = state.run_part("troop").unwrap_or_else(|| json!({"chars":{}}));
    if theme != super::rogue_4_mechanics::THEME {
        super::training_effects::apply_band(state, pkg, &theme, &granted_id, &mut troop)?;
    }

    let mut property = player.get("property").cloned().unwrap_or_else(|| json!({}));
    let mut module = state.run_part("module")
        .unwrap_or_else(|| json!({}));
    let mut totem_draws = 0_i64;
    {
        for buff in super::buffs::View::new(&theme).with_package(pkg).with_band(&granted_id).selected_at("opening") {
            match buff.key.as_str() {
                "set_dice" => {
                    if let Some(id) = buff.text("id") {
                        let mut dice = module.field_object("dice")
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
                    let up = buff.num("up").unwrap_or(0.0) as i64;
                    let cur = property.field_i64("maxLevel")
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
                "immediate_reward" if theme != super::rogue_4_mechanics::THEME => {
                    let (Some(id), Some(amount)) = (buff.text("id"), buff.num("count")) else {
                        continue;
                    };
                    if theme == "rogue_3" && id == "pool_all_totem" {
                        totem_draws = totem_draws.saturating_add(amount as i64);
                    } else if theme == "rogue_5" && id.ends_with("_stash_recruit_limit") {
                        if let Some(detail) = pkg.rogue_detail(&theme) {
                            super::training_effects::adjust_stash(&detail, &mut inventory, amount as i64)?;
                        }
                    } else if id.ends_with("_vision") {
                        // 抗干扰指数（分队开局 vision=3，官方 1045/1651 抓包）。
                        let max = if theme == "rogue_3" {
                            Some(super::rogue_3_chaos::effective_vision_max(pkg, &inventory))
                        } else {
                            vision_max(pkg, &theme)
                        };
                        let value = vision_value(&module).saturating_add(amount as i64);
                        set_vision_value(&mut module, value, max);
                    } else if theme == "rogue_2" && id == "rogue_2_hpmax" {
                        for key in ["max", "current"] {
                            let before = property["hp"][key].i64_or_zero();
                            property["hp"][key] = json!(before.saturating_add(amount as i64));
                        }
                    } else if theme == "rogue_2" && id == super::rogue_2_combat::SURVIVOR_CONTRACT {
                        if let Some(current) = state.get(&["rlv2", "current"]) {
                            super::rogue_2_modes::progress(pkg, &current, &mut player, "ITEM_GET", "RELIC", amount as i64);
                        }
                        let mut current = json!({"inventory":inventory});
                        add_inventory_relic(&mut current, &id, now);
                        super::rogue_2_combat::update_battle_layers(pkg, &mut current, None);
                        inventory = current["inventory"].take();
                    } else {
                        apply_resource_gain(&mut property, &id, amount as i64);
                    }
                }
                _ => {}
            }
        }
    }
    if totem_draws > 0 {
        let game = state.run_part("game").unwrap_or_default();
        let mut current = json!({"game":game,"player":player,"inventory":inventory,"module":module});
        let extra_required = current["game"]["mode"] == "CHALLENGE"
            && current["game"]["predefined"].as_str().and_then(|id| {
                pkg.rogue_detail(&theme)?.dict_record("Challenges", id)
            }).is_some_and(|row| dtnext_data::record::strings(row.list("ChallengeConditionDes"))
                .any(|line| line.split('，').any(|clause| clause == "初始获得额外密文板")));
        let extra = if extra_required {
            super::buffs::View::new(&theme).with_package(pkg).with_current(&current).with_band(&granted_id)
                .amount("opening", "rogue_3.extraOpeningTotems").filter(|n| *n > 0.0 && n.fract() == 0.0)
                .or_bad_request("该调查需要额外初始密文板，当前规则未提供数量")? as i64
        } else { 0 };
        for slot in 0..totem_draws.saturating_add(extra) {
            if let Some(id) = super::rogue_3_chaos::random_totem(&current, pkg, &format!("open-band-{slot}")) {
                super::battle_reward::gain_rogue_3_totem(state, pkg, &mut current, &id, now)?;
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
    if theme == super::rogue_4_mechanics::THEME {
        let detail = pkg.rogue_detail(&theme).or_internal("缺少萨卡兹主题数据")?;
        let mut current = super::rogue_4_mechanics::current(state)?;
        current["inventory"] = inventory;
        current["module"] = module;
        current["troop"] = troop;
        let pushes = super::rogue_4_relics::on_gain(
            state, pkg, &detail, &mut current, &mut player, &granted_id, now,
        )?;
        current["player"] = player;
        super::rogue_4_mechanics::write_current(state, current)?;
        return Ok(pushes);
    }
    super::recruit_effects::freeze_rogue_2_tactical_upgrades(state, pkg, &granted_id)?;
    state.save_part("player", player)?;
    state.save_part("inventory", inventory)?;
    state.save_part("module", module)?;
    state.save_part("troop", troop)?;
    Ok(Vec::new())
}

/// select 是已下发 initExploreTool.items 的键，选取时不得重读内容或推进事件序号。
pub fn choose_initial_explore_tool(
    state: &mut PlayerState,
    now: i64,
    select: &str,
) -> RuleResult<bool> {
    let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(false));
    let mut player = some_or!(current.get("player").cloned(), return Ok(false));
    let mut pending = common::pending_events(&player);
    let Some(position) = pending.iter().position(|event| {
        event.field_str("type") == Some("GAME_INIT_EXPLORE_TOOL")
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
            let count = item.field_i64("count").unwrap_or(1);
            Some((id, count))
        })
    else {
        return Ok(false);
    };
    pending.remove(position);
    player["pending"] = Value::Array(pending);
    if current["game"]["theme"].as_str() != Some("rogue_3")
        || player["cursor"]["zone"].i64_or_zero() > 0
    {
        player["state"] = json!("WAIT_MOVE");
    }
    current["player"] = player.clone();
    if current["game"]["theme"] == "rogue_3" && current["game"]["mode"] == "CHALLENGE" {
        super::rogue_3_modes::gain_tool(state, &mut current, &item_id, count, now)?;
    } else {
        add_explore_tool(&mut current, &item_id, count, now);
    }
    state.save_part("player", player)?;
    state.save_present(&current, &["inventory"])?;
    Ok(true)
}

pub fn give_up_game(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<GiveUpOutcome> {
    let theme = some_or!(current_theme(state), return Ok(GiveUpOutcome::NoRun));
    // 请求可能在上一场战斗结算已入队后重发；不能把待领取的胜利改成放弃。
    if state
        .get(&["rlv2", "current", "player", "pending"])
        .as_ref()
        .and_then(Value::as_array)
        .is_some_and(|events| {
            events.iter().any(|event| event.field_str("type") == Some("GAME_SETTLE"))
        })
    {
        return Ok(GiveUpOutcome::AlreadySettling);
    }
    let in_preparation =
        state.get_str(&["rlv2", "current", "player", "state"]).as_deref() == Some("INIT");
    if in_preparation && matches!(theme.as_str(), "rogue_1" | "rogue_3" | "rogue_6") {
        if theme == "rogue_6" {
            super::rogue_6_opening::abort(state)?;
        } else {
            crate::rlv2::settle::clear_current(state)?;
        }
        return Ok(GiveUpOutcome::Cleared);
    }
    if in_preparation
        && state.get_str(&["rlv2", "current", "game", "mode"]).as_deref() == Some("NORMAL")
    {
        // Native Init lists available starts, not whether this initiation may be
        // discarded without a settlement. Do not clear or settle the save by guessing.
        return Err(RuleError::bad_request("当前原包未标明该主题准备阶段的取消规则；可继续本次探索"));
    }
    let summary = crate::rlv2::settle::build_summary(state, pkg, now, 0)?;
    let event_index = next_event_index(state)?;
    let event = summary.event(state, event_index)?;
    state.set_value(&["rlv2", "current", "player", "pending"], json!([event]))?;
    state.set_value(&["rlv2", "current", "player", "state"], json!("PENDING"))?;
    summary.save_brief(state)?;
    Ok(GiveUpOutcome::Cleared)
}

/// 置顶保存在全局 rlv2.pinned，取消时须写 JSON null。
pub fn set_pinned(state: &mut PlayerState, pkg: &Package, id: Option<&str>) -> RuleResult<bool> {
    let target = match id {
        None | Some("") => Value::Null,
        Some(theme) => {
            if pkg.rogue_detail(theme).is_none() {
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
