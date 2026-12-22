//! Common CreateGame flow. Recipes supply only the steps that differ from the underlying package.
use super::{
    profile::{Mode, Topic},
    RunTxn,
};
use crate::rlv2::*;
use dtnext_rules_core::prelude::*;

mod activity;
mod band;
mod recipes;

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
            startbuff_choices(e.pkg, theme, &e.detail, e.now, e.pool)?,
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
        set_event_seq(state, self.opening_event_count)?;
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
                config.validate(theme)?;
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
