use super::*;

const PLAIN: Continuation = Continuation {
    initial: None,
    preset: None,
    preset_mode_only: false,
    tickets: None,
};
const MAPPED: Continuation = Continuation {
    preset: Some(|state, pkg, now, opening| {
        let (current, player, event) = opening.take_front();
        let theme = current["game"]["theme"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        crate::opening::finish_mapped_opening(state, pkg, now, &theme, current, player, event)
    }),
    preset_mode_only: true,
    tickets: Some(recruit::require_initial_tickets),
    ..PLAIN
};
const CASTLE: Continuation = Continuation {
    initial: Some(|state, pkg, now| {
        rogue_1_opening::finish_initial_event(state, pkg, now).map(|handled| handled.then(Vec::new))
    }),
    ..PLAIN
};
const INTERVIEW: Continuation = Continuation {
    preset: Some(|state, pkg, now, opening| {
        let (mut current, player, event) = opening.take_front();
        current["player"] = player;
        rogue_3_modes::finish_opening(state, pkg, now, current, event)
    }),
    tickets: Some(|pending, current| {
        RuleError::reject_if(
            !recruit::initial_tickets_processed(pending, current),
            "请先完成萨米初始招募与装备选择",
        )
    }),
    ..PLAIN
};
const NARRATOR: Continuation = Continuation {
    preset: Some(|state, pkg, now, opening| {
        let (mut current, mut player, event) = opening.take_front();
        if event["type"] == "GAME_INIT_TEAM" {
            current["player"] = player;
            rogue_4_mechanics::finish_narrator(state, pkg, current)?;
        } else {
            crate::opening::grant_mode_relics(
                state, pkg, now, Topic::Rogue4.id(), &mut current, &mut player, &event,
            )?;
            current["player"] = player;
            rogue_4_mechanics::write_current(state, current)?;
        }
        Ok(Vec::new())
    }),
    tickets: Some(recruit::require_initial_tickets),
    ..PLAIN
};
const GRID: Continuation = Continuation {
    initial: Some(|state, pkg, now| rogue_6_opening::finish_event(state, pkg, now).map(Some)),
    ..PLAIN
};

const COMMON: OpeningRecipe = OpeningRecipe {
    continuation: MAPPED,
    check: |_, _, _, _, _, _| Ok(None),
    after_outer_check: None,
    outer: None,
    queue: Queue::Standard(STANDARD),
    carry_property: false,
    preset_grade: None,
    require_settlement: None,
    band: &band::DEFAULT,
    tool: ToolRules {
        keep_initial_state_on_ground: false,
        challenge_grant: None,
    },
    module: crate::opening::ModuleHooks::NONE,
    hp_state_in_property: false,
    player: None,
    before_counters: None,
    before_snapshot: None,
    after_snapshot: None,
    after_publish: None,
    opening_push: None,
};

pub(crate) const ROGUE_1: OpeningRecipe = OpeningRecipe {
    band: &band::ROGUE_1,
    continuation: CASTLE,
    check: |state, pkg, detail, args, mode, now| {
        rogue_1_opening::check_entry(state, pkg, detail, args, mode, now)?;
        Ok(None)
    },
    queue: Queue::Themed(|state, e, game, _| {
        rogue_1_opening::prepare(state, e.pkg, &e.detail, &e.init, game, e.pool)
    }),
    preset_grade: Some(2),
    player: Some(prepare_rogue_1_player),
    ..COMMON
};

pub(crate) const ROGUE_2: OpeningRecipe = OpeningRecipe {
    band: &band::ROGUE_2,
    check: |state, pkg, detail, args, mode, now| {
        rogue_2_modes::check_entry(
            state,
            pkg,
            detail,
            mode,
            args.predefined_id.as_deref(),
            args.mode_grade,
            now,
        )
    },
    after_outer_check: Some(|state, pkg, detail, args, mode, now| {
        rogue_2_progress::check_entry(state, pkg, detail, mode, args.mode_grade, now)?;
        Ok(None)
    }),
    queue: Queue::Standard(StandardOpening {
        monthly_relics: &[
            "rogue_2_relic_fight_127", "rogue_2_relic_fight_107",
            "rogue_2_relic_fight_130", "rogue_2_relic_fight_30",
            "rogue_2_relic_fight_85", "rogue_2_relic_fight_80",
            "rogue_2_relic_fight_54", "rogue_2_relic_fight_132",
        ],
        reached_support: rogue_2_progress::support_available,
        ..STANDARD
    }),
    player: Some(|_, e, _, _, player| {
        if let Some(mission) = rogue_2_modes::opening_mission(&e.detail, e.mode(), e.predefined()) {
            player["innerMission"] = mission;
        }
        Ok(())
    }),
    after_snapshot: Some(prepare_rogue_2_run),
    ..COMMON
};

pub(crate) const ROGUE_3: OpeningRecipe = OpeningRecipe {
    band: &band::ROGUE_3,
    continuation: INTERVIEW,
    tool: ToolRules {
        keep_initial_state_on_ground: true,
        challenge_grant: Some(rogue_3_modes::gain_tool),
    },
    module: crate::opening::ModuleHooks {
        chaos_threshold: Some(rogue_3_chaos::initial_threshold),
        ..crate::opening::ModuleHooks::NONE
    },
    check: |state, pkg, detail, args, mode, now| {
        rogue_3_progress::check_entry(state, pkg, detail, args, mode, now)?;
        Ok(None)
    },
    outer: Some(|state, e| rogue_3_progress::sync(state, e.pkg, e.now).map(|_| ())),
    carry_property: true,
    player: Some(|state, e, game, _, player| {
        rogue_3_progress::prepare(state, e.pkg, game, player).map(|_| ())
    }),
    after_snapshot: Some(prepare_rogue_3_run),
    ..COMMON
};

pub(crate) const ROGUE_4: OpeningRecipe = OpeningRecipe {
    band: &band::ROGUE_4,
    continuation: NARRATOR,
    check: |state, pkg, detail, args, mode, now| {
        rogue_4_progress::check_entry(state, pkg, detail, args, mode, now)?;
        rogue_4_mechanics::narrator(pkg, detail, args.predefined_id.as_deref(), mode, now)
    },
    outer: Some(|state, e| rogue_4_progress::initialise_outer(state, e.pkg, &e.detail, e.now)),
    queue: Queue::Standard(StandardOpening {
        monthly_relics: &[
            "rogue_4_relic_fight_11", "rogue_4_relic_fight_5",
            "rogue_4_relic_fight_2", "rogue_4_relic_legacy_149",
            "rogue_4_relic_legacy_76", "rogue_4_relic_fight_19",
            "rogue_4_relic_fight_3", "rogue_4_relic_fight_15",
        ],
        exact_preset_bands: true,
        show_mapped_template: true,
        ..STANDARD
    }),
    before_counters: Some(|state, e, unlocked, current| {
        rogue_4_mechanics::initialise(state, e.pkg, current, unlocked, e.now)?;
        rogue_4_challenge::initialise(current);
        Ok(())
    }),
    after_publish: Some(|state, e| rogue_4_challenge::update(state, e.pkg)),
    ..COMMON
};

pub(crate) const ROGUE_5: OpeningRecipe = OpeningRecipe {
    band: &band::ROGUE_5,
    check: rogue_5_progress::check_entry,
    outer: Some(|state, e| {
        if e.mode == Mode::Normal {
            monthly::initialise_theme_missions(state, e.pkg, e.theme(), e.now)?;
        }
        Ok(())
    }),
    queue: Queue::Standard(StandardOpening {
        monthly_relics: &[
            "rogue_5_relic_fight_15", "rogue_5_relic_blockg_2",
            "rogue_5_relic_legacy_18", "rogue_5_relic_legacy_46",
            "rogue_5_relic_fight_2", "rogue_5_relic_legacy_80",
            "rogue_5_relic_fight_4", "rogue_5_relic_legacy_57",
        ],
        exact_preset_bands: true,
        ..STANDARD
    }),
    carry_property: true,
    require_settlement: Some(development::require_rogue_5_settlement),
    module: crate::opening::ModuleHooks {
        copper: Some(rogue_5_copper::projection),
        ..crate::opening::ModuleHooks::NONE
    },
    player: Some(|state, e, game, unlocked, player| {
        freeze_growth(state, e.theme(), unlocked)?;
        development::apply_rogue_5_initial(e.pkg, unlocked, game, player);
        Ok(())
    }),
    before_snapshot: Some(|_, e, unlocked, current| {
        let kits = development::rogue_5_value(e.pkg, unlocked, "display_divinationkit");
        consumable_add(current, "rogue_5_divinationkit", kits);
        Ok(())
    }),
    after_publish: Some(|state, e| rogue_5_progress::update_challenge(state, e.pkg)),
    ..COMMON
};

pub(crate) const ROGUE_6: OpeningRecipe = OpeningRecipe {
    band: &band::ROGUE_6,
    continuation: GRID,
    check: rogue_6_opening::check_entry,
    outer: Some(|state, e| {
        if e.mode == Mode::Normal {
            monthly::initialise_missions(state, e.pkg, e.now)?;
            rogue_6_progress::sync(state, e.pkg, e.now)?;
        }
        Ok(())
    }),
    queue: Queue::Themed(|state, e, game, mapped| {
        rogue_6_opening::prepare(
            state,
            e.pkg,
            &e.detail,
            &e.init,
            game,
            e.pool,
            mapped.take(),
        )
    }),
    hp_state_in_property: true,
    player: Some(|_, e, _, unlocked, player| {
        development::apply_initial(e.pkg, unlocked, player);
        Ok(())
    }),
    after_snapshot: Some(|state, e, unlocked, current| {
        let relics = rogue_6_relic_archive::unlock_snapshot(state, e.pkg, e.now)?;
        crate::ext::ext_set(state, rogue_6_relics::UNLOCKS, json!(relics))?;
        crate::ext::ext_set(
            state,
            &["rlv2", "run", "lifeGame"],
            unlocked.cloned().unwrap_or_else(|| json!({})),
        )?;
        scrap::initialise(
            state,
            e.pkg,
            current,
            &e.detail,
            e.mode(),
            e.args.mode_grade,
            e.now,
        )?;
        Ok(StageResult::default())
    }),
    opening_push: Some(push::scrap_limit),
    ..COMMON
};

fn freeze_growth(state: &mut PlayerState, theme: &str, nodes: Option<&Value>) -> RuleResult {
    crate::ext::ext_set(
        state,
        &["rlv2", "run", "growth", theme],
        nodes.cloned().unwrap_or_else(|| json!({})),
    )
    .map(|_| ())
}

fn prepare_rogue_1_player(
    state: &mut PlayerState,
    e: &Entry<'_, '_>,
    _: &Value,
    unlocked: Option<&Value>,
    player: &mut Value,
) -> RuleResult {
    freeze_growth(
        state,
        e.theme(),
        if e.mode.preset() { None } else { unlocked },
    )?;
    if e.mode == Mode::Challenge {
        if let Some(mission) = rogue_1_opening::opening_mission(&e.detail, e.predefined()) {
            player["innerMission"] = mission;
        }
    }
    if player["property"]["hp"]["max"] == 0 {
        player["property"]["hp"]["max"] = player["property"]["hp"]["current"].clone();
    }
    if !e.mode.preset() {
        development::apply_rogue_1_initial(e.pkg, unlocked, player);
    }
    Ok(())
}

fn prepare_rogue_2_run(
    state: &mut PlayerState,
    e: &Entry<'_, '_>,
    unlocked: Option<&Value>,
    current: &mut Value,
) -> RuleResult<StageResult> {
    let mut pushes = rogue_2_progress::opening(state, e.pkg, current, &e.init, unlocked, e.now)?;
    pushes.extend(rogue_2_modes::opening_virtues(
        state, e.pkg, &e.detail, current, e.now,
    )?);
    Ok(StageResult {
        events: None,
        pushes,
    })
}

fn prepare_rogue_3_run(
    state: &mut PlayerState,
    e: &Entry<'_, '_>,
    _: Option<&Value>,
    current: &mut Value,
) -> RuleResult<StageResult> {
    rogue_3_modes::prepare_run(state, e.pkg, &e.detail, &e.init, current, e.now)?;
    Ok(StageResult {
        events: Some(common::pending_slice(&current["player"]).len() as i64),
        pushes: Vec::new(),
    })
}
