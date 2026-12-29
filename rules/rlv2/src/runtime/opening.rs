//! Common CreateGame flow. Recipes supply only the steps that differ from the underlying package.

pub(crate) mod actions;
mod band;
mod recipes;
pub(crate) mod setup;
pub(crate) mod template;

use super::profile::{Mode, Topic};
use crate::*;
use dtnext_rules_core::prelude::*;

pub(crate) use band::{choose_band, BandPlan};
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
    monthly_relics: &'static [&'static str],
    reached_support: fn(&mut PlayerState, &Value) -> bool,
    exact_preset_bands: bool,
    show_mapped_template: bool,
}

const STANDARD: StandardOpening = StandardOpening {
    monthly_relics: &[],
    reached_support: |_, record| has_reached_zone3(record),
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
}

impl PendingOpening {
    fn take_front(mut self) -> (Value, Value, Value) {
        let event = self.pending.remove_at(0);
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
pub(crate) struct ToolRules {
    pub keep_initial_state_on_ground: bool,
    pub challenge_grant: Option<ToolGrant>,
}
pub(crate) struct OpeningRecipe {
    continuation: Continuation,
    band: &'static band::BandRules,
    pub tool: ToolRules,
    module: crate::opening::ModuleHooks,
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
    pub(crate) fn template_admits(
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

    pub(crate) fn require_policy(&self, pkg: &Package, mode: Option<&str>) -> RuleResult {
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
    let predefined = if e.mode.preset() {
        e.init.nonempty_str("PredefinedId").or_internal("预设模式缺少编号")?
    } else {
        ""
    };
    let preset = e.mode.preset() && !recipe.monthly_relics.is_empty();
    let support = !preset && (recipe.reached_support)(state, &record);
    let legacy: Vec<_> = record["legacy"].array_items()
        .filter(|_| !preset)
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut events = OpeningEvents::default();
    if preset {
        if e.mode == Mode::Challenge {
            let holdings = crate::opening::challenge_holdings(e.pkg, &e.detail, theme, predefined)?;
            events.mode_relics(&holdings.items);
        } else if let Some(relic) = crate::opening::month_entry(predefined, recipe.monthly_relics) {
            events.mode_relics(&[relic]);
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
        init_relic_items(state, e.pkg, theme, &e.detail, &e.init, e.mode(), e.now)?
    });
    events.gifts(init_gift_items(e.pkg, theme, &legacy));
    if support {
        events.support(
            theme,
            startbuff_choices(e.pkg, theme, &e.detail, crate::random::run_seed(state, &json!({"game": game})) as i64, e.pool)?,
            0,
        );
    }
    let random = e.mode.preset()
        || state.get_i64_or_zero(&[
            "rlv2",
            "outer",
            theme,
            "collect",
            "recruitSet",
            "recruit_group_random",
            "state",
        ]) > 0;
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
        if let Some(push) = recipe.opening_push {
            self.pushes.push(push());
        }
        Ok(self.pushes)
    }
}

pub(crate) fn create(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    args: &CreateGameArgs,
    map_config: Option<&map::RunMapConfig>,
    pool: Option<&RunPoolConfig>,
) -> RuleResult<Vec<Value>> {
    RuleError::reject_if(
        dtnext_rules_core::gamedata::feature_flag(pkg, "IsRoguelikeTopicFuncEnabled") == Some(false),
        "集成战略当前未开放新探索",
    )?;
    RuleError::reject_if(current_theme(state).is_some(), "请先完成当前探索的结算")?;
    let theme = args.theme.as_str();
    let detail = common::theme_detail(pkg, theme)?;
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
    let preset = seed_mode::select(state, &detail, args, now)?;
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
    crate::archive::collections::sync_theme(state, pkg, theme, now)?;
    if let Some(check) = recipe.after_outer_check {
        check(state, pkg, &e.detail, args, e.mode(), now)?;
    }
    if let Some(outer) = recipe.outer {
        outer(state, &e)?;
    }
    growth_bands::sync_theme(state, pkg, theme, &e.detail, now)?;
    state.set_value(&["rlv2", "outer", theme, "record", "last"], json!(now))?;
    let equivalent = match recipe.preset_grade.filter(|_| mode.preset()) {
        Some(grade) => grade,
        None => equivalent_grade(&e.detail, e.mode(), args.mode_grade)?,
    };
    let mut game = json!({
        "mode": e.mode(),
        "predefined": args.predefined_id.as_deref().filter(|id| !id.is_empty()),
        "theme": theme, "start": now, "modeGrade": args.mode_grade, "equivalentGrade": equivalent,
    });
    exploration::clear_run_context(state)?;
    if preset.is_some() {
        game["activity"] = json!(args.activity_id);
    }
    crate::random::begin(state, &detail, &game, preset)?;
    let pending = match recipe.queue {
        Queue::Standard(policy) => {
            standard_queue(state, &e, &mut game, mapped.as_ref(), policy)?
        }
        Queue::Themed(prepare) => prepare(state, &e, &mut game, &mut mapped)?,
    };
    if let Some(character) = mapped {
        crate::ext::ext_set(state, &["rlv2", "run", "mappedCharacter"], character)?;
    }
    reserve_opening_events(state, pending.len() as i64)?;
    if let Some(snapshot) = map_snapshot {
        crate::ext::ext_set(state, &["rlv2", "run", "mapConfigV1"], snapshot)?;
    }
    if let Some(snapshot) = pool_snapshot {
        crate::ext::ext_set(state, &["rlv2", "run", "poolConfigV1"], snapshot)?;
    }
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
        "module":module_state(pkg, theme, e.mode(), args.mode_grade, args.predefined_id.as_deref(), unlocked, recipe.module)?,
    });
    if let Some(before) = recipe.before_counters {
        before(state, &e, unlocked, &mut current)?;
    }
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
    if let Some(count) = after.events {
        reserve_opening_events(state, count)?;
    }
    OpeningPlan {
        current,
        pushes: after.pushes,
    }
    .publish(state, &e, recipe)
}

pub(crate) fn finish(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let theme = common::require_playable_theme(state, pkg)?;
    let topic = Topic::parse(&theme).or_bad_request("当前主题没有可用的开局配方")?;
    let continuation = topic.profile().opening.continuation;
    if let Some(initial) = continuation.initial {
        if let Some(pushes) = initial(state, pkg, now)? {
            return Ok(pushes);
        }
    }
    let mut current = common::require_current(state)?;
    let mut player = super::take_player(&mut current)?;
    RuleError::reject_if(player["state"] != "INIT", "集成战略对局已进入地图")?;
    player["pending"]
        .as_array()
        .or_internal("开局事件队列缺失")?;
    let mut pending = super::pending::PendingQueue::take(&mut player);
    let kind = pending.front().and_then(|event| event.field_str("type"));
    if matches!(kind, Some("GAME_INIT_MODE_RELIC" | "GAME_INIT_TEAM")) {
        let eligible = !continuation.preset_mode_only
            || matches!(
                current["game"]["mode"].as_str(),
                Some("CHALLENGE" | "MONTH_TEAM")
            );
        if let Some(preset) = continuation.preset.filter(|_| eligible) {
            return preset(
                state,
                pkg,
                now,
                PendingOpening {
                    current,
                    player,
                    pending,
                },
            );
        }
    }
    if let Some(tickets) = continuation.tickets {
        tickets(pending.as_slice(), &current)?;
    }

    if kind == Some("GAME_INIT_MODE_RELIC") {
        pending.remove_at(0);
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
    )
}
