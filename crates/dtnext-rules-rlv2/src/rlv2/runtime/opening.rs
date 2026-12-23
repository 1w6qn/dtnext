//! Common CreateGame flow. Recipes supply only the steps that differ from the underlying package.
use super::{
    profile::{Mode, Topic},
    RunTxn,
};
use crate::rlv2::*;
use dtnext_rules_core::prelude::*;

mod activity {
    //! Authored historical activities are not ordinary starts with an extra label.
    use super::Mode;
    use dtnext_rules_core::prelude::*;

    pub(super) fn require_playable(
        pkg: &Package, detail: &Record<'_>, id: Option<&str>, mode: Mode, now: i64,
    ) -> RuleResult {
        let Some(id) = id.filter(|id| !id.is_empty()) else { return Ok(()); };
        let activity = detail.table("Activity").or_bad_request("当前主题没有该集成战略活动")?;
        let row = activity.dict_record("BasicDatas", id)
            .filter(|row| row.str("Id") == Some(id)).or_bad_request("当前主题没有该集成战略活动")?;
        let start = row.i64("StartTime").filter(|&ts| ts > 0).or_internal("原包活动缺少开始时间")?;
        let end = row.i64("EndTime").filter(|&ts| ts >= start).or_internal("原包活动缺少有效结束时间")?;
        RuleError::reject_if(!(start..=end).contains(&now), "集成战略活动不在原包开放时段")?;
        RuleError::reject_if(
            row.i64("ValidMode") != Some(crate::rlv2::mode_id(mode.id())), "集成战略活动不支持该模式",
        )?;
        let kind = row.i64("Type").and_then(|raw| pkg.enum_name("enum__Torappu_RoguelikeActivityType", raw));
        if kind == Some("SEED_MODE") && row.bool("IsPresentSeedMode") == Some(true) {
            let native = activity.table("ActivityTable")
                .and_then(|data| data.dict_record("SeedModeDict", id))
                .and_then(|data| data.list("OfficialSeedDataList"));
            RuleError::internal_if(native.is_none_or(|rows| rows.is_empty()), "原包缺少该活动预设目录")?;
            // The display tokens and difficulty suffix do not specify native map
            // construction. Never silently run the regular randomized opening.
            return Err(RuleError::bad_request("该历史预设缺少已验证的种子输入和同图生成规则，不能以常规地图替代"));
        }
        Err(RuleError::bad_request("该原包活动类型尚无可验证的开局规则"))
    }
}
mod band;
mod recipes {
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
            crate::rlv2::opening::finish_mapped_opening(state, pkg, now, &theme, current, player, event)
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
            if opening.team {
                rogue_4_mechanics::finish_narrator(state, pkg, opening.current)?;
            } else {
                rogue_4_progress::finish_initial_holdings(state, pkg, now, opening.current)?;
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
        module: crate::rlv2::opening::ModuleHooks::NONE,
        hp_state_in_property: false,
        player: None,
        before_counters: None,
        before_snapshot: None,
        after_snapshot: None,
        after_publish: None,
        opening_push: None,
    };

    pub(in crate::rlv2) const ROGUE_1: OpeningRecipe = OpeningRecipe {
        band: &band::ROGUE_1,
        continuation: CASTLE,
        check: |state, pkg, detail, args, mode, now| {
            rogue_1_opening::check_entry(state, pkg, detail, args, mode, now)?;
            Ok(None)
        },
        queue: Queue::Themed(|state, e, game, _| {
            rogue_1_opening::prepare(state, e.pkg, &e.detail, &e.init, game, e.now, e.pool)
        }),
        preset_grade: Some(2),
        player: Some(prepare_rogue_1_player),
        ..COMMON
    };

    pub(in crate::rlv2) const ROGUE_2: OpeningRecipe = OpeningRecipe {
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
        after_snapshot: Some(prepare_rogue_2_run),
        ..COMMON
    };

    pub(in crate::rlv2) const ROGUE_3: OpeningRecipe = OpeningRecipe {
        band: &band::ROGUE_3,
        continuation: INTERVIEW,
        tool: ToolRules {
            keep_initial_state_on_ground: true,
            challenge_grant: Some(rogue_3_modes::gain_tool),
        },
        module: crate::rlv2::opening::ModuleHooks {
            chaos_threshold: Some(rogue_3_chaos::initial_threshold),
            ..crate::rlv2::opening::ModuleHooks::NONE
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

    pub(in crate::rlv2) const ROGUE_4: OpeningRecipe = OpeningRecipe {
        band: &band::ROGUE_4,
        continuation: NARRATOR,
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

    pub(in crate::rlv2) const ROGUE_5: OpeningRecipe = OpeningRecipe {
        band: &band::ROGUE_5,
        check: rogue_5_progress::check_entry,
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
        require_settlement: Some(development::require_rogue_5_settlement),
        module: crate::rlv2::opening::ModuleHooks {
            copper: Some(rogue_5_copper::projection),
            ..crate::rlv2::opening::ModuleHooks::NONE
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

    pub(in crate::rlv2) const ROGUE_6: OpeningRecipe = OpeningRecipe {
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
            state, e.pkg, &e.detail, current, e.now, e.pool,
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
}

pub(in crate::rlv2) use band::{choose_band, BandPlan};
pub(super) use recipes::{ROGUE_1, ROGUE_2, ROGUE_3, ROGUE_4, ROGUE_5, ROGUE_6};

type Gate = fn(
    &mut PlayerState,
    &Package,
    &Record<'_>,
    &CreateGameArgs,
    &str,
    i64,
) -> RuleResult<Option<Value>>;
type OuterStep = fn(&mut PlayerState, &Entry<'_, '_>) -> RuleResult;
type PlayerStep =
    fn(&mut PlayerState, &Entry<'_, '_>, &Value, Option<&Value>, &mut Value) -> RuleResult;
type RunStep = fn(&mut PlayerState, &Entry<'_, '_>, Option<&Value>, &mut Value) -> RuleResult;
type Events =
    fn(&mut PlayerState, &Entry<'_, '_>, &mut Value, &mut Option<Value>) -> RuleResult<Vec<Value>>;
type LateStep =
    fn(&mut PlayerState, &Entry<'_, '_>, Option<&Value>, &mut Value) -> RuleResult<StageResult>;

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
    fn theme(&self) -> &'static str {
        self.topic.id()
    }
    fn mode(&self) -> &'static str {
        self.mode.id()
    }
    fn predefined(&self) -> &str {
        self.args.predefined_id.as_deref().unwrap_or_default()
    }
}

#[derive(Default)]
struct StageResult {
    events: Option<i64>,
    pushes: Vec<Value>,
}

#[derive(Clone, Copy)]
struct StandardOpening {
    preset_relics: Option<fn(&Package, &Record<'_>, &str, &str) -> RuleResult<Vec<String>>>,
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

type InitialContinuation =
    fn(&mut PlayerState, &crate::Context<'_>, i64) -> RuleResult<Option<Vec<Value>>>;
type PresetContinuation =
    fn(&mut PlayerState, &crate::Context<'_>, i64, PendingOpening) -> RuleResult<Vec<Value>>;
type InitialTicketGate = fn(&[Value], &Value) -> RuleResult;

struct PendingOpening {
    current: Value,
    player: Value,
    pending: super::pending::PendingQueue,
    team: bool,
}

impl PendingOpening {
    fn take_front(mut self) -> (Value, Value, Value) {
        let event = self.pending.events_mut().remove(0);
        self.pending.install(&mut self.player);
        (self.current, self.player, event)
    }
}

#[derive(Clone, Copy)]
struct Continuation {
    initial: Option<InitialContinuation>,
    preset: Option<PresetContinuation>,
    preset_mode_only: bool,
    tickets: Option<InitialTicketGate>,
}

type ToolGrant = fn(&mut PlayerState, &mut Value, &str, i64, i64) -> RuleResult;

#[derive(Clone, Copy, Default)]
pub(in crate::rlv2) struct ToolRules {
    pub keep_initial_state_on_ground: bool,
    pub challenge_grant: Option<ToolGrant>,
}
pub(in crate::rlv2) struct OpeningRecipe {
    continuation: Continuation,
    band: &'static band::BandRules,
    pub tool: ToolRules,
    module: crate::rlv2::opening::ModuleHooks,
    check: Gate,
    after_outer_check: Option<Gate>,
    outer: Option<OuterStep>,
    queue: Queue,
    carry_property: bool,
    preset_grade: Option<i64>,
    require_settlement: Option<fn(&Package) -> RuleResult>,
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
        &self,
        state: &mut PlayerState,
        pkg: &Package,
        detail: &Record<'_>,
        args: &CreateGameArgs,
        mode: &str,
        now: i64,
    ) -> bool {
        (self.check)(state, pkg, detail, args, mode, now).is_ok()
            && self
                .after_outer_check
                .is_none_or(|check| check(state, pkg, detail, args, mode, now).is_ok())
    }

    pub(in crate::rlv2) fn require_policy(&self, pkg: &Package, mode: Option<&str>) -> RuleResult {
        if let Some(require) = self
            .require_settlement
            .filter(|_| mode.is_none_or(|mode| mode == "NORMAL"))
        {
            require(pkg)?;
        }
        Ok(())
    }
}

fn standard_queue(
    state: &mut PlayerState,
    e: &Entry<'_, '_>,
    game: &mut Value,
    mapped: Option<&Value>,
    recipe: StandardOpening,
) -> RuleResult<Vec<Value>> {
    let theme = e.theme();
    let record = state
        .get(&["rlv2", "outer", theme, "record"])
        .unwrap_or(Value::Null);
    let predefined = e.init.str("PredefinedId").unwrap_or_default();
    let preset = e.mode.preset() && recipe.preset_relics.is_some();
    let support = !preset && (recipe.reached_support)(state, &record);
    let legacy: Vec<String> = (!preset)
        .then_some(&record)
        .and_then(|record| record.field_array("legacy"))
        .map(|rows| {
            rows.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let mut events = OpeningEvents::default();
    if preset {
        if let Some(relics) = recipe.preset_relics {
            events.mode_relics(&relics(e.pkg, &e.detail, e.mode(), predefined)?);
        }
    }
    if let Some(character) = mapped {
        let template = if recipe.show_mapped_template {
            &character["currentTmpl"]
        } else {
            &Value::Null
        };
        events.push(
            "GAME_INIT_TEAM",
            "initTeam",
            json!({
                "team": predefined,
                "chars": [{
                    "charId": character["charId"], "tmplId": template,
                    "uniEquipIdOfChar": character["currentEquip"], "type": "MONTHLY",
                }],
            }),
        );
    }
    events.bands(if preset && recipe.exact_preset_bands {
        band_options(vec_strings(&e.init, "InitialBandRelic"))
    } else {
        init_relic_items(state, e.pkg, theme, &e.detail, &e.init, e.mode(), e.now)
    });
    events.gifts(init_gift_items(e.pkg, theme, &legacy));
    if support {
        events.support(
            theme,
            startbuff_choices(e.pkg, theme, &e.detail, crate::rlv2::random::RunRandom::load(state)?.derive(crate::rlv2::random::RngDomain::Opening,&["support"]), e.pool)?,
            0,
        );
    }
    let random = !recipe.random_group_locked
        || preset
        || state.get_i64(&[
            "rlv2",
            "outer",
            theme,
            "collect",
            "recruitSet",
            "recruit_group_random",
            "state",
        ]) == Some(1);
    events.recruit(
        recruit_groups(&e.init, random),
        preset.then_some(predefined),
    );
    if let Some(items) = challenge_explore_tool_items(&e.detail, e.mode()) {
        events.push(
            "GAME_INIT_EXPLORE_TOOL",
            "initExploreTool",
            json!({"items":items}),
        );
    }
    game["outer"] = if legacy.is_empty() {
        json!({"support":support})
    } else {
        json!({"support":support,"legacy":legacy})
    };
    Ok(events.finish(theme))
}

struct OpeningPlan {
    current: Value,
    opening_event_count: i64,
    map_snapshot: Option<Value>,
    pool_snapshot: Option<Value>,
    pushes: Vec<Value>,
}

impl OpeningPlan {
    fn publish(
        mut self,
        state: &mut PlayerState,
        e: &Entry<'_, '_>,
        recipe: &OpeningRecipe,
    ) -> RuleResult<Vec<Value>> {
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
        crate::ext::ext_set_i64(state, &["rlv2","eventSeq"], self.opening_event_count)?;
        if let Some(push) = recipe.opening_push {
            self.pushes.push(push());
        }
        Ok(self.pushes)
    }
}

pub(in crate::rlv2) fn create(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    args: &CreateGameArgs,
    map_config: Option<&map::RunMapConfig>,
    pool: Option<&RunPoolConfig>,
) -> RuleResult<Vec<Value>> {
    RunTxn::apply(state, |state| {
        RuleError::reject_if(
            dtnext_rules_core::gamedata::feature_flag(pkg, "IsRoguelikeTopicFuncEnabled") == Some(false),
            "集成战略当前未开放新探索",
        )?;
        let theme = args.theme.as_str();
        let detail = pkg
            .rogue_detail(theme)
            .ok_or_else(|| RuleError::bad_request(format!("未知集成战略主题：{theme}")))?;
        RuleError::reject_if(
            !common::topic_open(state, pkg, theme, now),
            "集成战略尚未解锁或该主题尚未开放",
        )?;
        let topic = Topic::parse(theme).ok_or_else(|| {
            RuleError::bad_request(format!("主题 {theme} 没有可用的集成战略运行配方"))
        })?;
        let profile = topic.profile();
        let recipe = profile.opening;
        let map_snapshot = map_config
            .map(|config| {
                config.validate(pkg, theme)?;
                serde_json::to_value(config).map_err(RuleError::from)
            })
            .transpose()?;
        let pool_snapshot = pool
            .filter(|config| !config.is_empty())
            .map(|config| {
                config.validate(theme)?;
                serde_json::to_value(config).map_err(RuleError::from)
            })
            .transpose()?;
        let mode = Mode::parse(&args.mode)
            .ok_or_else(|| RuleError::bad_request(format!("未知集成战略模式：{}", args.mode)))?;
        activity::require_playable(pkg, &detail, args.activity_id.as_deref(), mode, now)?;
        let init = find_init_row(
            &detail,
            mode.id(),
            args.mode_grade,
            args.predefined_id.as_deref(),
        )
        .ok_or_else(|| {
            RuleError::bad_request(format!(
                "未知集成战略难度：{}/{}",
                args.mode, args.mode_grade
            ))
        })?;
        let e = Entry {
            pkg,
            now,
            args,
            topic,
            mode,
            detail,
            init,
            pool,
        };
        recipe.require_policy(pkg, Some(mode.id()))?;
        let mut mapped = (recipe.check)(state, pkg, &e.detail, args, e.mode(), now)?;
        let previous = recipe
            .carry_property
            .then(|| state.get(&["rlv2", "current", "player", "property"]))
            .flatten();
        ensure_outer_theme(state, pkg, theme, &e.detail, &e.init)?;
        if let Some(check) = recipe.after_outer_check {
            check(state, pkg, &e.detail, args, e.mode(), now)?;
        }
        if let Some(outer) = recipe.outer {
            outer(state, &e)?;
        }
        growth_bands::sync_theme(state, pkg, theme, &e.detail, now)?;
        state.set_value(&["rlv2", "outer", theme, "record", "last"], json!(now))?;
        let equivalent = recipe
            .preset_grade
            .filter(|_| mode.preset())
            .unwrap_or_else(|| equivalent_grade(&e.detail, e.mode(), args.mode_grade));
        let mut game = json!({
            "mode": e.mode(),
            "predefined": args.predefined_id.as_deref().filter(|id| !id.is_empty()),
            "theme": theme, "start": now, "modeGrade": args.mode_grade, "equivalentGrade": equivalent,
        });
        exploration::clear_run_context(state)?;
        settle::start_run_facts(state)?;
        crate::rlv2::random::RunRandom::begin(state, &game, None)?;
        let pending = match recipe.queue {
            Queue::Standard(policy) => {
                standard_queue(state, &e, &mut game, mapped.as_ref(), policy)?
            }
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
            "module":module_state(pkg, theme, e.mode(), args.mode_grade, args.predefined_id.as_deref(), unlocked, recipe.module),
        });
        if let Some(before) = recipe.before_counters {
            before(state, &e, unlocked, &mut current)?;
        }
        settle::start_exchange_score(state, pkg, &current)?;
        if profile.stash_recruit {
            current["inventory"]["stashRecruit"] = json!([]);
            let extra = development::effects::amount(
                pkg,
                theme,
                unlocked,
                development::effects::Effect::StashLimit,
                None,
            );
            current["inventory"]["stashRecruitLimit"] = json!(training_effects::initialise_stash(
                pkg, &e.detail, &current, extra
            )?);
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
            current,
            map_snapshot,
            pool_snapshot,
            pushes: after.pushes,
            opening_event_count: after.events.unwrap_or(opening_event_count),
        }
        .publish(state, &e, recipe)
    })
}

pub(in crate::rlv2) fn finish(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> RuleResult<Vec<Value>> {
    RunTxn::apply(state, |state| {
        let theme = common::require_playable_theme(state, pkg)?;
        let topic = Topic::parse(&theme).or_bad_request("当前主题没有可用的开局配方")?;
        let continuation = topic.profile().opening.continuation;
        if let Some(initial) = continuation.initial {
            if let Some(pushes) = initial(state, pkg, now)? {
                return Ok(pushes);
            }
        }
        let current = common::require_current(state)?;
        let mut player = common::player_from_current(&current)?;
        RuleError::reject_if(player["state"] != "INIT", "集成战略对局已进入地图")?;
        player["pending"]
            .as_array()
            .or_internal("开局事件队列缺失")?;
        let mut pending = super::pending::PendingQueue::from_player(&player);
        let kind = pending.front().and_then(|event| event.field_str("type"));
        if matches!(kind, Some("GAME_INIT_MODE_RELIC" | "GAME_INIT_TEAM")) {
            let eligible = !continuation.preset_mode_only
                || matches!(
                    current["game"]["mode"].as_str(),
                    Some("CHALLENGE" | "MONTH_TEAM")
                );
            if let Some(preset) = continuation.preset.filter(|_| eligible) {
                let team = kind == Some("GAME_INIT_TEAM");
                return preset(
                    state,
                    pkg,
                    now,
                    PendingOpening {
                        current,
                        player,
                        pending,
                        team,
                    },
                );
            }
        }
        if let Some(tickets) = continuation.tickets {
            tickets(pending.as_slice(), &current)?;
        }

        if kind == Some("GAME_INIT_MODE_RELIC") {
            pending.events_mut().remove(0);
            pending.install(&mut player);
            state.save_part("player", player)?;
            return Ok(Vec::new());
        }
        exploration::enter_first_main_floor(
            state,
            pkg,
            now,
            &theme,
            current,
            player,
            pending.as_slice().len() as i64,
        )
    })
}

pub(in crate::rlv2) mod actions {
    use dtnext_rules_core::prelude::*;

    use crate::rlv2::*;

    use crate::rlv2::runtime::{pending::PendingQueue, profile::Topic, Decision, RunTxn};

    pub fn create_game(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        now: i64,
        args: &CreateGameArgs,
        map_config: Option<&crate::rlv2::map::RunMapConfig>,
        pool_config: Option<&RunPoolConfig>,
    ) -> RuleResult<Vec<Value>> {
        runtime::opening::create(state, pkg, now, args, map_config, pool_config)
    }

    pub fn choose_initial_relic(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        now: i64,
        select: &str,
    ) -> RuleResult<Vec<Value>> {
        runtime::opening::choose_band(state, pkg, now, select)
    }

    /// select 是已下发 initExploreTool.items 的键，选取时不得重读内容或推进事件序号。
    pub fn choose_initial_explore_tool(
        state: &mut PlayerState,
        now: i64,
        select: &str,
    ) -> RuleResult<bool> {
        RunTxn::decide(state, |candidate| {
            choose_explore_tool(candidate, now, select).map(|changed| {
                if changed {
                    Decision::Commit(true)
                } else {
                    Decision::Unchanged(false)
                }
            })
        })
    }

    fn choose_explore_tool(state: &mut PlayerState, now: i64, select: &str) -> RuleResult<bool> {
        let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(false));
        let mut player = some_or!(current.get("player").cloned(), return Ok(false));
        let mut pending = PendingQueue::from_player(&player);
        let Some((position, offer)) = pending.find_kind("GAME_INIT_EXPLORE_TOOL") else {
            return Ok(false);
        };
        let Some((item_id, count)) = offer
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
        pending.events_mut().remove(position);
        pending.install(&mut player);
        let tools = current["game"]["theme"]
            .as_str()
            .and_then(Topic::parse)
            .map(|topic| topic.profile().opening.tool)
            .unwrap_or_default();
        if !tools.keep_initial_state_on_ground || player["cursor"]["zone"].i64_or_zero() > 0 {
            player["state"] = json!("WAIT_MOVE");
        }
        current["player"] = player.clone();
        if let Some(grant) = tools
            .challenge_grant
            .filter(|_| current["game"]["mode"] == "CHALLENGE")
        {
            grant(state, &mut current, &item_id, count, now)?;
        } else {
            add_explore_tool(&mut current, &item_id, count, now);
        }
        state.save_part("player", player)?;
        state.save_present(&current, &["inventory"])?;
        Ok(true)
    }

    pub fn give_up_game(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<GiveUpOutcome> {
        RunTxn::decide(state, |candidate| {
            let result = give_up(candidate, pkg, now)?;
            Ok(if matches!(result, GiveUpOutcome::Cleared) {
                Decision::Commit(result)
            } else {
                Decision::Unchanged(result)
            })
        })
    }

    fn give_up(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<GiveUpOutcome> {
        let theme = some_or!(current_theme(state), return Ok(GiveUpOutcome::NoRun));
        // 请求可能在上一场战斗结算已入队后重发；不能把待领取的胜利改成放弃。
        if state
            .get(&["rlv2", "current", "player", "pending"])
            .as_ref()
            .and_then(Value::as_array)
            .is_some_and(|events| {
                events
                    .iter()
                    .any(|event| event.field_str("type") == Some("GAME_SETTLE"))
            })
        {
            return Ok(GiveUpOutcome::AlreadySettling);
        }
        let in_preparation = state
            .get_str(&["rlv2", "current", "player", "state"])
            .as_deref()
            == Some("INIT");
        if in_preparation {
            if let Some(abort) = Topic::parse(&theme).and_then(|topic| topic.profile().abort_opening) {
                abort(state)?;
                return Ok(GiveUpOutcome::Cleared);
            }
        }
        if in_preparation
            && state
                .get_str(&["rlv2", "current", "game", "mode"])
                .as_deref()
                == Some("NORMAL")
        {
            // Native Init lists available starts, not whether this initiation may be
            // discarded without a settlement. Do not clear or settle the save by guessing.
            return Err(RuleError::bad_request(
                "当前原包未标明该主题准备阶段的取消规则；可继续本次探索",
            ));
        }
        let summary = crate::rlv2::settle::build_summary(state, pkg, now, crate::rlv2::route::RunTermination::Abandoned)?;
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
}
