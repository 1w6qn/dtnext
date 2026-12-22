//! Common CreateGame flow. Recipes supply only the steps that differ from the underlying package.
use super::{profile::{Mode, Topic}, RunTxn};
use crate::rlv2::*;
use dtnext_rules_core::prelude::*;

type Gate = fn(&mut PlayerState, &Package, &Record<'_>, &CreateGameArgs, &str, i64) -> RuleResult<Option<Value>>;
type OuterStep = fn(&mut PlayerState, &Entry<'_, '_>) -> RuleResult;
type PlayerStep = fn(&mut PlayerState, &Entry<'_, '_>, &Value, Option<&Value>, &mut Value) -> RuleResult;
type RunStep = fn(&mut PlayerState, &Entry<'_, '_>, Option<&Value>, &mut Value) -> RuleResult;
type Events = fn(&mut PlayerState, &Entry<'_, '_>, &mut Value, &mut Option<Value>) -> RuleResult<Vec<Value>>;
type LateStep = fn(&mut PlayerState, &Entry<'_, '_>, Option<&Value>, &mut Value) -> RuleResult<StageResult>;

struct Entry<'a, 'p> {
    pkg: &'a crate::Context<'p>,
    topic: Topic,
    mode: Mode,
    detail: Record<'a>,
    init: Record<'a>,
    now: i64,
    args: &'a CreateGameArgs,
    pool: Option<&'a RunPoolConfig>,
}

impl Entry<'_, '_> {
    fn theme(&self) -> &'static str { self.topic.id() }
    fn mode(&self) -> &'static str { self.mode.id() }
    fn predefined(&self) -> &str { self.args.predefined_id.as_deref().unwrap_or_default() }
}

#[derive(Default)]
struct StageResult {
    events: Option<i64>,
    pushes: Vec<Value>,
}

#[derive(Clone, Copy)]
struct StandardOpening {
    preset_relics: Option<fn(&str, &str) -> &'static [&'static str]>,
    reached_support: fn(&mut PlayerState, &Value) -> bool,
    random_group_locked: bool,
    exact_preset_bands: bool,
    show_mapped_template: bool,
}

const STANDARD: StandardOpening = StandardOpening {
    preset_relics: None,
    reached_support: |_, record| has_reached_zone3(record),
    random_group_locked: false,
    exact_preset_bands: false,
    show_mapped_template: false,
};

#[derive(Clone, Copy)]
enum Queue {
    Standard(StandardOpening),
    Themed(Events),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Continuation {
    Castle,
    MappedPreset,
    Interview,
    Narrator,
    Grid,
}

pub(in crate::rlv2) struct OpeningRecipe {
    continuation: Continuation,
    check: Gate,
    after_outer_check: Option<Gate>,
    outer: Option<OuterStep>,
    queue: Queue,
    carry_property: bool,
    preset_grade: Option<i64>,
    require_settlement: bool,
    hp_state_in_property: bool,
    player: Option<PlayerStep>,
    before_counters: Option<RunStep>,
    before_snapshot: Option<RunStep>,
    after_snapshot: Option<LateStep>,
    after_publish: Option<OuterStep>,
    opening_push: Option<fn() -> Value>,
}

impl OpeningRecipe {
    pub(in crate::rlv2) fn template_admits(
        &self, state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, args: &CreateGameArgs,
        mode: &str, now: i64,
    ) -> bool {
        (self.check)(state, pkg, detail, args, mode, now).is_ok()
            && self.after_outer_check.is_none_or(|check| check(state, pkg, detail, args, mode, now).is_ok())
    }

    pub(in crate::rlv2) fn require_policy(&self, pkg: &Package, mode: Option<&str>) -> RuleResult {
        if self.require_settlement && mode.is_none_or(|mode| mode == "NORMAL") {
            development::require_rogue_5_settlement(pkg)?;
        }
        Ok(())
    }
}

const COMMON: OpeningRecipe = OpeningRecipe {
    continuation: Continuation::MappedPreset,
    check: |_, _, _, _, _, _| Ok(None),
    after_outer_check: None,
    outer: None,
    queue: Queue::Standard(STANDARD),
    carry_property: false,
    preset_grade: None,
    require_settlement: false,
    hp_state_in_property: false,
    player: None,
    before_counters: None,
    before_snapshot: None,
    after_snapshot: None,
    after_publish: None,
    opening_push: None,
};

pub(super) const ROGUE_1: OpeningRecipe = OpeningRecipe {
    continuation: Continuation::Castle,
    check: |state, pkg, detail, args, mode, now| {
        rogue_1_opening::check_entry(state, pkg, detail, args, mode, now)?;
        Ok(None)
    },
    queue: Queue::Themed(|state, e, game, _| {
        rogue_1_opening::prepare(state, e.pkg, &e.detail, &e.init, game, e.now, e.pool)
    }),
    preset_grade: Some(2),
    player: Some(prepare_castle_player),
    ..COMMON
};

pub(super) const ROGUE_2: OpeningRecipe = OpeningRecipe {
    check: |state, pkg, detail, args, mode, now| {
        rogue_2_modes::check_entry(state, pkg, detail, mode, args.predefined_id.as_deref(), args.mode_grade, now)
    },
    after_outer_check: Some(|state, pkg, detail, args, mode, now| {
        rogue_2_progress::check_entry(state, pkg, detail, mode, args.mode_grade, now)?;
        Ok(None)
    }),
    queue: Queue::Standard(StandardOpening {
        preset_relics: Some(rogue_2_modes::opening_relics),
        reached_support: rogue_2_progress::support_available,
        random_group_locked: true,
        ..STANDARD
    }),
    player: Some(|_, e, _, _, player| {
        if let Some(mission) = rogue_2_modes::opening_mission(&e.detail, e.mode(), e.predefined()) {
            player["innerMission"] = mission;
        }
        Ok(())
    }),
    after_snapshot: Some(open_mizuki_run),
    ..COMMON
};

pub(super) const ROGUE_3: OpeningRecipe = OpeningRecipe {
    continuation: Continuation::Interview,
    check: |state, pkg, detail, args, mode, now| {
        rogue_3_progress::check_entry(state, pkg, detail, args, mode, now)?;
        Ok(None)
    },
    outer: Some(|state, e| rogue_3_progress::sync(state, e.pkg, e.now).map(|_| ())),
    carry_property: true,
    player: Some(|state, e, game, _, player| {
        rogue_3_progress::prepare(state, e.pkg, game, player).map(|_| ())
    }),
    after_snapshot: Some(open_expedition_run),
    ..COMMON
};

pub(super) const ROGUE_4: OpeningRecipe = OpeningRecipe {
    continuation: Continuation::Narrator,
    check: |state, pkg, detail, args, mode, now| {
        rogue_4_progress::check_entry(state, pkg, detail, args, mode, now)?;
        rogue_4_mechanics::narrator(pkg, detail, args.predefined_id.as_deref(), mode, now)
    },
    outer: Some(|state, e| rogue_4_progress::initialise_outer(state, e.pkg, &e.detail, e.now)),
    queue: Queue::Standard(StandardOpening {
        preset_relics: Some(rogue_4_progress::opening_relics),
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

pub(super) const ROGUE_5: OpeningRecipe = OpeningRecipe {
    check: |state, pkg, detail, args, mode, now| {
        rogue_5_progress::check_entry(state, pkg, detail, args, mode, now)?;
        Ok(None)
    },
    outer: Some(|state, e| {
        if e.mode == Mode::Normal {
            monthly::initialise_theme_missions(state, e.pkg, e.theme(), e.now)?;
        }
        Ok(())
    }),
    queue: Queue::Standard(StandardOpening {
        preset_relics: Some(rogue_5_progress::opening_relics),
        exact_preset_bands: true,
        ..STANDARD
    }),
    carry_property: true,
    require_settlement: true,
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

pub(super) const ROGUE_6: OpeningRecipe = OpeningRecipe {
    continuation: Continuation::Grid,
    check: rogue_6_opening::check_entry,
    outer: Some(|state, e| {
        if e.mode == Mode::Normal {
            monthly::initialise_missions(state, e.pkg, e.now)?;
            rogue_6_progress::sync(state, e.pkg, e.now)?;
        }
        Ok(())
    }),
    queue: Queue::Themed(|state, e, game, mapped| {
        rogue_6_opening::prepare(state, e.pkg, &e.detail, &e.init, game, e.pool, mapped.take())
    }),
    hp_state_in_property: true,
    player: Some(|_, e, _, unlocked, player| {
        development::apply_initial(e.pkg, unlocked, player);
        Ok(())
    }),
    after_snapshot: Some(|state, e, unlocked, current| {
        let relics = rogue_6_relic_archive::unlock_snapshot(state, e.pkg, e.now)?;
        crate::ext::ext_set(state, rogue_6_relics::UNLOCKS, json!(relics))?;
        crate::ext::ext_set(state, &["rlv2", "run", "lifeGame"], unlocked.cloned().unwrap_or_else(|| json!({})))?;
        scrap::initialise(state, e.pkg, current, &e.detail, e.mode(), e.args.mode_grade, e.now)?;
        Ok(StageResult::default())
    }),
    opening_push: Some(push::scrap_limit),
    ..COMMON
};

fn freeze_growth(state: &mut PlayerState, theme: &str, nodes: Option<&Value>) -> RuleResult {
    crate::ext::ext_set(state, &["rlv2", "run", "growth", theme], nodes.cloned().unwrap_or_else(|| json!({}))).map(|_| ())
}

fn prepare_castle_player(
    state: &mut PlayerState, e: &Entry<'_, '_>, _: &Value, unlocked: Option<&Value>, player: &mut Value,
) -> RuleResult {
    freeze_growth(state, e.theme(), if e.mode.preset() { None } else { unlocked })?;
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

fn open_mizuki_run(
    state: &mut PlayerState, e: &Entry<'_, '_>, unlocked: Option<&Value>, current: &mut Value,
) -> RuleResult<StageResult> {
    let mut pushes = rogue_2_progress::opening(state, e.pkg, current, &e.init, unlocked, e.now)?;
    pushes.extend(rogue_2_modes::opening_virtues(state, e.pkg, &e.detail, current, e.now, e.pool)?);
    Ok(StageResult { events: None, pushes })
}

fn open_expedition_run(
    state: &mut PlayerState, e: &Entry<'_, '_>, _: Option<&Value>, current: &mut Value,
) -> RuleResult<StageResult> {
    rogue_3_modes::prepare_run(state, e.pkg, &e.detail, &e.init, current, e.now)?;
    Ok(StageResult { events: Some(common::pending_slice(&current["player"]).len() as i64), pushes: Vec::new() })
}

fn standard_queue(
    state: &mut PlayerState, e: &Entry<'_, '_>, game: &mut Value, mapped: Option<&Value>,
    recipe: StandardOpening,
) -> RuleResult<Vec<Value>> {
    let theme = e.theme();
    let record = state.get(&["rlv2", "outer", theme, "record"]).unwrap_or(Value::Null);
    let predefined = e.init.str("PredefinedId").unwrap_or_default();
    let preset = e.mode.preset() && recipe.preset_relics.is_some();
    let support = !preset && (recipe.reached_support)(state, &record);
    let legacy: Vec<String> = (!preset).then_some(&record).and_then(|record| record.field_array("legacy"))
        .map(|rows| rows.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    let mut events = OpeningEvents::default();
    if preset {
        if let Some(relics) = recipe.preset_relics {
            events.mode_relics(relics(e.mode(), predefined));
        }
    }
    if let Some(character) = mapped {
        let template = if recipe.show_mapped_template { &character["currentTmpl"] } else { &Value::Null };
        events.push("GAME_INIT_TEAM", "initTeam", json!({
            "team": predefined,
            "chars": [{
                "charId": character["charId"], "tmplId": template,
                "uniEquipIdOfChar": character["currentEquip"], "type": "MONTHLY",
            }],
        }));
    }
    events.bands(if preset && recipe.exact_preset_bands {
        band_options(vec_strings(&e.init, "InitialBandRelic"))
    } else {
        init_relic_items(state, e.pkg, theme, &e.detail, &e.init, e.mode())
    });
    events.gifts(init_gift_items(e.pkg, theme, &legacy));
    if support {
        events.support(theme, startbuff_choices(e.pkg, theme, &e.detail, e.now, e.pool)?, 0);
    }
    let random = !recipe.random_group_locked || preset
        || state.get_i64(&["rlv2", "outer", theme, "collect", "recruitSet", "recruit_group_random", "state"]) == Some(1);
    events.recruit(recruit_groups(&e.init, random), preset.then_some(predefined));
    if let Some(items) = challenge_explore_tool_items(&e.detail, e.mode()) {
        events.push("GAME_INIT_EXPLORE_TOOL", "initExploreTool", json!({"items":items}));
    }
    game["outer"] = if legacy.is_empty() { json!({"support":support}) }
        else { json!({"support":support,"legacy":legacy}) };
    Ok(events.finish(theme))
}

pub(in crate::rlv2) struct BandPlan {
    pub pending: super::pending::PendingQueue,
    pub choice_key: String,
    pub item: String,
    pub count: i64,
}

impl BandPlan {
    pub(in crate::rlv2) fn select(player: &Value, topic: Topic, selection: &str) -> RuleResult<Option<Self>> {
        use super::{pending::PendingQueue, profile::BandOrder};
        let order = topic.profile().band_order;
        if order == BandOrder::GridOpening {
            RuleError::reject_if(!player["pending"].is_array(), "请先完成当前黑流树海开局步骤")?;
        }
        let mut pending = PendingQueue::from_player(player);
        let Some((position, offer)) = pending.find_kind("GAME_INIT_RELIC") else { return Ok(None); };
        if position != 0 {
            match order {
                BandOrder::RequireFront => return Err(RuleError::bad_request("请先完成当前古堡开局步骤")),
                BandOrder::GridOpening => return Err(RuleError::bad_request("请先完成当前黑流树海开局步骤")),
                BandOrder::WaitForFront => return Ok(None),
                BandOrder::Any => {}
            }
        }
        let Some((key, item)) = crate::rlv2::opening::resolve_initial_relic(offer, selection) else {
            return Ok(None);
        };
        let Some(id) = item.field_str("id").filter(|id| !id.is_empty()) else { return Ok(None); };
        let choice_key = key.to_owned();
        let id = id.to_owned();
        let count = item.field_i64("count").unwrap_or(1);
        pending.events_mut().remove(position);
        Ok(Some(Self { pending, choice_key, item: id, count }))
    }
}

struct OpeningPlan {
    current: Value,
    opening_event_count: i64,
    map_snapshot: Option<Value>,
    pool_snapshot: Option<Value>,
    pushes: Vec<Value>,
}

impl OpeningPlan {
    fn publish(mut self, state: &mut PlayerState, e: &Entry<'_, '_>, recipe: &OpeningRecipe) -> RuleResult<Vec<Value>> {
        state.set_value(&["rlv2", "current"], self.current)?;
        if let Some(after) = recipe.after_publish {
            after(state, e)?;
        }
        if let Some(snapshot) = self.map_snapshot {
            crate::ext::ext_set(state, &["rlv2", "run", "mapConfigV1"], snapshot)?;
        }
        if let Some(snapshot) = self.pool_snapshot {
            crate::ext::ext_set(state, &["rlv2", "run", "poolConfigV1"], snapshot)?;
        }
        set_event_seq(state, self.opening_event_count)?;
        if let Some(push) = recipe.opening_push {
            self.pushes.push(push());
        }
        Ok(self.pushes)
    }
}

pub(in crate::rlv2) fn create(
    state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, args: &CreateGameArgs,
    map_config: Option<&map::RunMapConfig>, pool: Option<&RunPoolConfig>,
) -> RuleResult<Vec<Value>> {
    RunTxn::apply(state, |state| {
        let theme = args.theme.as_str();
        let detail = pkg.rogue_detail(theme).ok_or_else(|| RuleError::bad_request(format!("未知集成战略主题：{theme}")))?;
        RuleError::reject_if(!common::topic_open(state, pkg, theme, now), "集成战略尚未解锁或该主题尚未开放")?;
        let topic = Topic::parse(theme).ok_or_else(|| RuleError::bad_request(format!("主题 {theme} 没有可用的集成战略运行配方")))?;
        let profile = topic.profile();
        let recipe = profile.opening;
        let map_snapshot = map_config.map(|config| {
            config.validate(theme)?;
            serde_json::to_value(config).map_err(RuleError::from)
        }).transpose()?;
        let pool_snapshot = pool.filter(|config| !config.is_empty()).map(|config| {
            config.validate(theme)?;
            serde_json::to_value(config).map_err(RuleError::from)
        }).transpose()?;
        let mode = Mode::parse(&args.mode).ok_or_else(|| RuleError::bad_request(format!("未知集成战略模式：{}", args.mode)))?;
        let init = find_init_row(&detail, mode.id(), args.mode_grade, args.predefined_id.as_deref())
            .ok_or_else(|| RuleError::bad_request(format!("未知集成战略难度：{}/{}", args.mode, args.mode_grade)))?;
        let e = Entry { pkg, now, args, topic, mode, detail, init, pool };
        recipe.require_policy(pkg, Some(mode.id()))?;
        let mut mapped = (recipe.check)(state, pkg, &e.detail, args, e.mode(), now)?;
        let previous = recipe.carry_property.then(|| state.get(&["rlv2", "current", "player", "property"])).flatten();
        ensure_outer_theme(state, pkg, theme, &e.detail, &e.init)?;
        if let Some(check) = recipe.after_outer_check {
            check(state, pkg, &e.detail, args, e.mode(), now)?;
        }
        if let Some(outer) = recipe.outer {
            outer(state, &e)?;
        }
        state.set_value(&["rlv2", "outer", theme, "record", "last"], json!(now))?;
        let equivalent = recipe.preset_grade.filter(|_| mode.preset())
            .unwrap_or_else(|| equivalent_grade(&e.detail, e.mode(), args.mode_grade));
        let mut game = json!({
            "mode": e.mode(),
            "predefined": args.predefined_id.as_deref().filter(|id| !id.is_empty()),
            "theme": theme, "start": now, "modeGrade": args.mode_grade, "equivalentGrade": equivalent,
        });
        if let Some(activity) = args.activity_id.as_deref().filter(|a| !a.is_empty()) {
            game["activity"] = json!(activity);
        }
        exploration::clear_run_context(state)?;
        let pending = match recipe.queue {
            Queue::Standard(policy) => standard_queue(state, &e, &mut game, mapped.as_ref(), policy)?,
            Queue::Themed(prepare) => prepare(state, &e, &mut game, &mut mapped)?,
        };
        if let Some(character) = mapped {
            crate::ext::ext_set(state, &["rlv2", "run", "mappedCharacter"], character)?;
        }
        let opening_event_count = pending.len() as i64;
        let mut player = json!({
            "state":"INIT", "property":init_property(&e.detail, &e.init, previous.as_ref())?,
            "cursor":{"zone":0,"position":null}, "trace":[], "pending":pending,
            "status":{"bankPut":0}, "toEnding":default_ending(theme), "chgEnding":false,
        });
        if recipe.hp_state_in_property {
            player["property"]["hpShowState"] = json!("NORMAL");
        } else {
            player["hpShowState"] = json!("NORMAL");
        }
        let unlocked = state.get(&["rlv2", "outer", theme, "buff", "unlocked"]);
        let unlocked = unlocked.as_ref();
        if let Some(player_step) = recipe.player {
            player_step(state, &e, &game, unlocked, &mut player)?;
        }
        let mut current = json!({
            "player":player, "map":{"zones":{}},
            "troop":{"chars":{},"expedition":[],"expeditionDetails":{},"expeditionReturn":null,"hasExpeditionReturn":false},
            "inventory":{"relic":{},"recruit":{},"trap":null,"consumable":{},"exploreTool":{}},
            "game":game, "buff":{"tmpHP":0,"capsule":null,"squadBuff":[]}, "record":{"brief":null},
            "module":module_state(pkg, theme, e.mode(), args.mode_grade, args.predefined_id.as_deref(), unlocked),
        });
        if let Some(before) = recipe.before_counters {
            before(state, &e, unlocked, &mut current)?;
        }
        settle::start_exchange_score(state, pkg, &current)?;
        if profile.stash_recruit {
            current["inventory"]["stashRecruit"] = json!([]);
            let extra = development::effects::amount(pkg, theme, unlocked, development::effects::Effect::StashLimit, None);
            current["inventory"]["stashRecruitLimit"] = json!(training_effects::initialise_stash(pkg, &e.detail, &current, extra)?);
        }
        if let Some(before) = recipe.before_snapshot {
            before(state, &e, unlocked, &mut current)?;
        }
        training_effects::snapshot(state, pkg, theme)?;
        let after = match recipe.after_snapshot {
            Some(after) => after(state, &e, unlocked, &mut current)?,
            None => StageResult::default(),
        };
        OpeningPlan {
            current, map_snapshot, pool_snapshot, pushes: after.pushes,
            opening_event_count: after.events.unwrap_or(opening_event_count),
        }.publish(state, &e, recipe)
    })
}

pub(in crate::rlv2) fn finish(
    state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64,
) -> RuleResult<Vec<Value>> {
    RunTxn::apply(state, |state| {
        let theme = common::require_playable_theme(state, pkg)?;
        let topic = Topic::parse(&theme).or_bad_request("当前主题没有可用的开局配方")?;
        let continuation = topic.profile().opening.continuation;
        if continuation == Continuation::Grid {
            return rogue_6_opening::finish_event(state, pkg, now);
        }
        if continuation == Continuation::Castle && rogue_1_opening::finish_initial_event(state, pkg, now)? {
            return Ok(Vec::new());
        }
        let mut current = common::require_current(state)?;
        let mut player = common::player_from_current(&current)?;
        RuleError::reject_if(player["state"] != "INIT", "集成战略对局已进入地图")?;
        player["pending"].as_array().or_internal("开局事件队列缺失")?;
        let mut pending = super::pending::PendingQueue::from_player(&player);
        let kind = pending.front().and_then(|event| event.field_str("type"));
        if matches!(kind, Some("GAME_INIT_MODE_RELIC" | "GAME_INIT_TEAM")) {
            match continuation {
                Continuation::MappedPreset
                    if matches!(current["game"]["mode"].as_str(), Some("CHALLENGE" | "MONTH_TEAM")) =>
                {
                    let event = pending.events_mut().remove(0);
                    pending.install(&mut player);
                    return crate::rlv2::opening::finish_mapped_opening(
                        state, pkg, now, &theme, current, player, event,
                    );
                }
                Continuation::Interview => {
                    let event = pending.events_mut().remove(0);
                    pending.install(&mut player);
                    current["player"] = player;
                    return rogue_3_modes::finish_opening(state, pkg, now, current, event);
                }
                Continuation::Narrator => {
                    if kind == Some("GAME_INIT_TEAM") {
                        rogue_4_mechanics::finish_narrator(state, pkg, current)?;
                    } else {
                        rogue_4_progress::finish_initial_holdings(state, pkg, now, current)?;
                    }
                    return Ok(Vec::new());
                }
                _ => {}
            }
        }
        match continuation {
            Continuation::MappedPreset | Continuation::Narrator => {
                recruit::require_initial_tickets(pending.as_slice(), &current)?;
            }
            Continuation::Interview if !recruit::initial_tickets_processed(pending.as_slice(), &current) => {
                return Err(RuleError::bad_request("请先完成萨米初始招募与装备选择"));
            }
            _ => {}
        }
        if kind == Some("GAME_INIT_MODE_RELIC") {
            pending.events_mut().remove(0);
            pending.install(&mut player);
            state.save_part("player", player)?;
            return Ok(Vec::new());
        }
        exploration::enter_first_main_floor(
            state, pkg, now, &theme, current, player, pending.as_slice().len() as i64,
        )
    })
}
