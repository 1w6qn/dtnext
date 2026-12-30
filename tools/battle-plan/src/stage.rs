mod boxes;
pub(crate) mod enemy;
pub(crate) mod presets;
pub(crate) mod racing;
mod route;
mod sandbox;
mod setup;
mod signal;
pub(crate) use setup::Assignment;
mod waves;

use crate::{
    context::BattleContext,
    map::{Board, CARDINAL},
    roster::{Effect, FPS, Operator},
    rules::Rules,
    source::{Catalog, Entry, Identity},
};
use anyhow::{Context, Result, bail, ensure};
use dtnext_plan_stream::Budget;
use serde::Serialize;
use std::collections::BTreeSet;

pub const MAX_TIME: u32 = 4 * 3600 * FPS;

// 2.8.01 的 TimeManager.Fixed Timestep。录像回调读到的时标可能滞后。
pub(crate) const STEP_UNITS: u32 = 69_905;
pub(crate) const UNITS_PER_SECOND: u32 = 1 << 21;
pub(crate) const STEP_SECONDS: f64 = STEP_UNITS as f64 / UNITS_PER_SECOND as f64;

pub fn frames(seconds: f32) -> Result<u32> {
    ensure!(
        seconds.is_finite() && seconds >= 0.0 && seconds <= (MAX_TIME / FPS) as f32,
        "invalid_time"
    );
    Ok((seconds * FPS as f32).round() as u32)
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct BlockedAttack {
    pub defense_bonus: i32,
    pub scale: f32,
}
#[derive(Clone, Debug, Serialize)]
pub struct Enemy {
    pub id: String,
    pub hp: i32,
    pub attack: i32,
    pub defense: i32,
    pub res: i32,
    pub level_type: Option<i64>,
    pub element_resistance: f32,
    pub damage_resistance: f32,
    pub ep_recovery: f32,
    pub element_immune: bool,
    pub interval: u32,
    pub base_attack_time: f32,
    pub attack_speed: f32,
    pub speed: f32,
    pub radius: f32,
    pub block: u8,
    pub life: Option<i32>,
    pub not_count: bool,
    #[serde(skip)]
    known_allegiance: bool,
    pub(crate) prefab: Option<String>,
    pub(crate) motion: Option<crate::roster::timing::enemy::Binding>,
    pub(crate) neutral: Option<enemy::NeutralRule>,
    pub effect: Effect,
    pub regeneration: f32,
    pub mass: i32,
    pub taunt: i32,
    pub required_block: u8,
    pub targets: u8,
    pub cross_splash: bool,
    pub square_splash: bool,
    pub unblockable: bool,
    pub untargetable: bool,
    pub immune_damage: bool,
    pub(crate) blocked_attack: Option<BlockedAttack>,
    pub rooted: bool,
    pub can_exit: bool,
    pub immortal: bool,
    pub one_per_hit: bool,
    pub airborne: bool,
    pub lowest_defense_first: bool,
    pub stun_immune: bool,
    pub silence_immune: Option<bool>,
    pub status_resist: bool,
    pub(crate) abilities: enemy::Abilities,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) spawning: Option<enemy::Spawning>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Timing {
    Travel(u32),
    Wait(u32),
    Play(u32),
    Wave(u32),
    Fragment(u32),
    Jump,
    Unreachable,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Node {
    pub cell: u16,
    pub destination: crate::map::Point,
    pub reach: f32,
    pub(crate) guide: usize,
    pub after: Timing,
    pub remaining: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackEnd {
    Exit,
    Patrol { restart: usize },
    Hold,
}

#[derive(Debug, Serialize)]
pub struct Track {
    pub end: TrackEnd,
    pub air: bool,
    pub random_range: crate::map::Point,
    pub nodes: Vec<Node>,
    #[serde(skip)]
    pub(crate) anchors: Vec<usize>,
    #[serde(skip)]
    pub(crate) diag: bool,
    #[serde(skip)]
    pub(crate) every_tile: bool,
    #[serde(skip)]
    pub(crate) smooth_reach: bool,
}
impl Track {
    pub(crate) fn approach(&self) -> impl Iterator<Item = &Node> {
        self.nodes
            .iter()
            .rev()
            .skip(usize::from(self.end == TrackEnd::Exit))
    }
    pub fn duration(&self, enemy: &Enemy) -> u32 {
        if self.end != TrackEnd::Exit || enemy.rooted || !enemy.can_exit {
            return u32::MAX;
        }
        self.nodes.iter().fold(0u32, |n, x| {
            n.saturating_add(match x.after {
                Timing::Travel(d) => move_frames(d, enemy),
                Timing::Wait(t) => t,
                Timing::Unreachable => u32::MAX,
                _ => 0,
            })
        })
    }
}
pub fn move_frames(d: u32, e: &Enemy) -> u32 {
    (d as f32 * FPS as f32 / (CARDINAL as f32 * e.speed))
        .round()
        .max(1.) as u32
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Spawn {
    pub ordinal: usize,
    pub tick: u32,
    pub(crate) nominal_tick: u32,
    pub(crate) countdown_tick: u32,
    pub(crate) event_tick: u32,
    pub(crate) reservation_tick: u32,
    pub(crate) birth_delay: u32,
    pub fragment: u32,
    pub fragment_index: usize,
    pub action_index: usize,
    pub track: usize,
    pub enemy: usize,
    pub gate: bool,
    pub block_fragment: bool,
    pub unharmful: bool,
}
impl Spawn {
    pub(crate) fn summoned(ordinal: usize, enemy: usize, track: usize, unharmful: bool) -> Self {
        Self {
            ordinal,
            enemy,
            track,
            unharmful,
            tick: 0,
            nominal_tick: 0,
            countdown_tick: 0,
            event_tick: 0,
            reservation_tick: 0,
            birth_delay: 0,
            fragment: 0,
            fragment_index: 0,
            action_index: 0,
            gate: false,
            block_fragment: false,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ActionTiming {
    pub fragment: usize,
    pub index: usize,
    pub kind: i64,
    pub count: usize,
    pub start: u32,
    pub delay: u32,
    pub gap: u32,
    pub(crate) delay_seconds: f32,
    pub(crate) interval_seconds: f32,
    pub(crate) birth_delay: f32,
    pub countdown_start: u32,
    pub countdown_delay: u32,
    pub countdown_gap: u32,
    pub auto_preview_route: bool,
    pub auto_display_enemy_info: bool,
    pub block_fragment: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) script_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) trigger_tick: Option<u32>,
}
#[derive(Debug)]
pub struct Wave {
    pub(crate) cues: Vec<setup::Cue>,
    pub actions: Vec<ActionTiming>,
    pub spawns: Vec<Spawn>,
    pub earliest: u32,
    pub max_wait: Option<u32>,
    pub post: u32,
}
#[derive(Debug)]
pub struct Stage {
    pub identity: Identity,
    pub code: String,
    pub name: String,
    pub board: Board,
    pub rules: Rules,
    pub ops: Vec<Operator>,
    pub(crate) timings: Vec<crate::roster::timing::Profile>,
    pub(crate) predeployed: Vec<crate::sim::Pick>,
    pub(crate) hangars: BTreeSet<u16>,
    pub(crate) locked_cards: BTreeSet<usize>,
    pub(crate) reserved: BTreeSet<usize>,
    pub fixed_roster: bool,
    pub enemies: Vec<Enemy>,
    pub tracks: Vec<Track>,
    pub(crate) ground_routes: Vec<(u16, u16)>,
    pub waves: Vec<Wave>,
    pub(crate) sandbox: Option<sandbox::Sandbox>,
    pub(crate) trees: Vec<Spawn>,
    pub expected: usize,
    pub required_total: usize,
    pub necrosis_duration: u32,
    pub warnings: BTreeSet<String>,
    pub max_base: bool,
    pub draws: Vec<crate::variants::Draw>,
    pub(crate) map_seed: Option<i32>,
    pub(crate) battle_rng: Option<crate::rng::BattleRng>,
}

impl Stage {
    pub(crate) fn operator_instances(&self, id: &str) -> &[Operator] {
        let first = self.ops.partition_point(|op| op.member.id.as_str() < id);
        let end = self.ops.partition_point(|op| op.member.id.as_str() <= id);
        &self.ops[first..end]
    }

    pub(crate) fn operator_index(&self, id: &str) -> Option<usize> {
        // 同名的玩家卡排在预置实例之前。显式传入别名时精确选择场景实例。
        let i = self.ops.partition_point(|op| op.member.id.as_str() < id);
        self.ops
            .get(i)
            .filter(|op| op.member.id == id)
            .map(|_| i)
            .or_else(|| {
                self.ops
                    .iter()
                    .position(|op| op.predefined_key.as_deref() == Some(id))
            })
    }

    pub(crate) fn operator(&self, id: &str) -> Result<&Operator> {
        let index = self
            .operator_index(id)
            .with_context(|| format!("本关没有可用干员 {id}"))?;
        Ok(&self.ops[index])
    }

    pub fn load_variant(c: &Catalog, e: &Entry, b: &Budget, variant: Option<u64>) -> Result<Self> {
        Self::load_battle(c, e, b, variant, c.battle_seed, &c.context)
    }

    pub fn load_battle(
        c: &Catalog,
        e: &Entry,
        b: &Budget,
        variant: Option<u64>,
        battle_seed: Option<i32>,
        context: &BattleContext,
    ) -> Result<Self> {
        Self::load_with_roster(c, e, b, variant, battle_seed, context, &c.roster)
    }

    pub(crate) fn load_with_roster(
        c: &Catalog,
        e: &Entry,
        b: &Budget,
        variant: Option<u64>,
        battle_seed: Option<i32>,
        context: &BattleContext,
        roster: &crate::OperatorPool,
    ) -> Result<Self> {
        ensure!(
            variant.is_none() || battle_seed.is_none(),
            "假设分支与实际战斗种子不能混用"
        );
        if b.should_stop() {
            bail!("interrupted")
        }
        let (row, buf, mut identity) = c.root(e)?;
        if racing::detected(row) {
            racing::inspect(c, e, row, buf, context.racing.as_ref())?;
            bail!("sandbox_racing_simulation_unsupported");
        }
        ensure!(context.racing.is_none(), "racing_input_outside_race");
        let mut preset = presets::read(&c.pkg, row, e.difficulty, e.predefined)?;
        let support = signal::prepare(c, row, buf, &mut preset);
        let no_characters = preset.character_insts.is_empty()
            && preset.character_cards.is_empty()
            && (preset.predefined && preset.training && !preset.selectable
                || row
                    .table("Options")
                    .is_some_and(|opt| Rules::scripted_only(opt, &preset)));
        let assembled = setup::roster(c, &preset, roster, no_characters)?;
        let roster = assembled.as_ref().unwrap_or(roster);
        identity.roster_hash.clone_from(&roster.hash);
        identity.battle_seed = battle_seed;
        identity.context = context.resolved(&c.pkg)?;
        let context = &identity.context;
        context.check_basement(e, c, row, buf)?;
        let mut warnings = roster_warnings(roster);
        warnings.extend(preset.gaps.iter().cloned());
        if preset.fixed {
            warnings.insert("fixed_roster_from_stage".into());
        }
        let topic = e.rogue_topic();
        let rogue = topic.is_some();
        if rogue && context.conditions.is_empty() {
            warnings.insert("missing_mode_context".into());
        }
        if let Some(mode) = &e.mode {
            warnings.extend(mode.gaps.iter().cloned());
            if mode.requires_context && !context.has_mode_input(mode.table()) {
                warnings.insert("missing_mode_context".into());
            }
        }
        let (board, mut ops, rules) = Rules::load(
            &c.pkg,
            e,
            row,
            buf,
            &roster.ops,
            &preset,
            context,
            &mut warnings,
        )?;
        for op in &mut ops {
            if let Some(reason) = op
                .traits
                .bard
                .as_ref()
                .and_then(|v| v.stage_gaps(&c.pkg, &e.id))
            {
                op.gaps.push(reason);
            }
        }
        let predeployed = setup::positions(&preset, &board, &ops)?;
        let mut timings = vec![crate::roster::timing::Profile::default(); ops.len()];
        let mut bound = Vec::new();
        for (i, op) in ops.iter().enumerate() {
            if let Some((id, profile)) = c.motions.profiles.get_key_value(&op.member.id) {
                timings[i] = profile.select(usize::from(op.member.skill.unwrap_or(1)));
                bound.push((id, timings[i]));
            }
        }
        if !predeployed.is_empty() {
            warnings.insert("predeployed_timing_and_slots_unverified".into());
        }
        if preset.fixed
            && row
                .records("Waves")
                .flat_map(|w| w.records("Fragments"))
                .flat_map(|f| f.records("Actions"))
                .any(|a| a.i64("ActionType") == Some(2))
        {
            warnings.insert("tutorial_script_not_simulated".into());
        }
        if preset.fixed && !preset.character_cards.iter().any(|p| p.hidden) {
            warnings.remove("memory_roster_unverified");
        }
        ensure!(no_characters || !ops.is_empty(), "no_eligible_operators");
        if no_characters {
            warnings.insert("scripted_stage_objective_unverified".into());
        }
        if !roster.max_base
            && ops.iter().any(|op| {
                op.member.skill_level.is_some_and(|l| l > 0)
                    && op.skill.is_none()
                    && op.income.is_none()
            })
        {
            warnings.insert("selected_skill_not_simulated".into());
        }
        let fixed_map_seed = row
            .i64("RandomSeed")
            .and_then(|v| i32::try_from(v).ok())
            .filter(|seed| *seed >= 0);
        let map_seed = context.map_seed.or(fixed_map_seed);
        if map_seed.is_none() {
            warnings.insert("missing_runtime_map_seed".into());
        } else if fixed_map_seed.is_some() && map_seed != fixed_map_seed {
            warnings.insert("hypothetical_map_seed_override".into());
        }
        let mut draws = Vec::new();
        let mut battle_rng = battle_seed.map(crate::rng::BattleRng::new);
        let selected = if let Some(index) = variant {
            let deck = crate::variants::Deck::read(c, row, buf, &rules, b)?;
            identity.variant = Some(index);
            warnings.insert("hypothetical_random_variant".into());
            Some(deck.select(index)?)
        } else if battle_rng.is_some() || (rogue && context.rogue_battle.is_some()) {
            let deck = crate::variants::Deck::weighted(c, row, buf, &rules, b)?;
            if !deck.shared_packs.is_empty() {
                warnings.insert("shared_or_unanchored_random_pack_unverified".into());
            }
            if !deck.groups.is_empty() {
                warnings.insert("local_weighted_rng_unverified".into());
                if rogue {
                    warnings.insert("rogue_retained_choices_and_mimics_unverified".into());
                    if context.rogue_battle.is_none() {
                        warnings.insert("missing_rogue_battle_zero_seed_empty_boxes_trial".into());
                    }
                }
            }
            if let Some(topic) = topic {
                let constants = c.pkg.rogue_detail(topic).and_then(|d| d.table("GameConst"));
                let defaults = crate::context::RogueBattle::default();
                let input = context.rogue_battle.as_ref().unwrap_or(&defaults);
                Some(deck.sample_rogue(input, constants, &preset, &mut draws, &mut warnings)?)
            } else {
                let rng = battle_rng.as_mut().context("missing_battle_seed")?;
                Some(deck.sample(rng, "battle", &mut draws)?)
            }
        } else {
            None
        };
        let necrosis_duration = frames(
            c.pkg
                .record("ep_breakbuff_table", "EpBreakbuffs", "DARK")
                .and_then(|effect| effect.f32("EnemyElementBreakDuration"))
                .context("missing_enemy_necrosis_duration")?,
        )?;
        ensure!(necrosis_duration > 0, "invalid_enemy_necrosis_duration");
        let sandbox = sandbox::Sandbox::read(e, c, row, buf, context, &mut warnings)?;
        let ground_routes = if rules.crate_card.is_some() {
            route::ground_routes(&board, row, &mut warnings)
        } else {
            Vec::new()
        };
        let mut stage = Self {
            ground_routes,
            sandbox,
            identity,
            code: e.code.clone(),
            name: e.name.clone(),
            board,
            rules,
            ops,
            timings,
            predeployed,
            hangars: BTreeSet::new(),
            locked_cards: BTreeSet::new(),
            reserved: BTreeSet::new(),
            fixed_roster: preset.fixed,
            enemies: Vec::new(),
            tracks: Vec::new(),
            waves: Vec::new(),
            trees: Vec::new(),
            expected: 0,
            required_total: 0,
            necrosis_duration,
            warnings,
            max_base: roster.max_base,
            draws,
            map_seed,
            battle_rng,
        };
        let free_roam = e.mode.as_ref().is_some_and(|m| {
            matches!(
                m.kind.as_str(),
                "SandboxV2StageData" | "SandboxV3SubStageData"
            )
        });
        if free_roam {
            stage
                .warnings
                .insert("sandbox_aggro_and_pursuit_not_simulated".into());
            stage
                .warnings
                .insert("sandbox_node_objective_not_simulated".into());
        }
        waves::load(&mut stage, c, row, buf, selected.as_ref(), free_roam, b)?;
        if let Some(topic) = topic
            && selected.is_some()
        {
            boxes::resolve(&mut stage, c, row, buf, &preset, topic);
        }
        setup::cues(&mut stage, &preset)?;
        signal::bind(&mut stage, &preset, support)?;
        if let Some(danger) = &stage.rules.environment.danger {
            if danger.step_limits.len() != stage.waves.len() {
                stage
                    .warnings
                    .insert("danger_wave_limits_not_aligned".into());
            }
            for enemy in &stage.enemies {
                if enemy.id == "enemy_6032_fxdjj" {
                    stage.warnings.insert(format!(
                        "enemy:{}:danger_acceleration_not_simulated",
                        enemy.id
                    ));
                }
            }
        }
        let enemy_bindings: Vec<_> = stage
            .enemies
            .iter()
            .filter_map(|e| Some((e.prefab.as_ref()?, e.motion.as_ref()?)))
            .collect();
        if !bound.is_empty() || !enemy_bindings.is_empty() {
            stage.identity.timing_hash = Some(dtnext_data::resources::sha256(&serde_json::to_vec(
                &(bound, enemy_bindings),
            )?));
        }
        if stage
            .tracks
            .iter()
            .any(|t| t.random_range != crate::map::Point::default())
        {
            stage.warnings.insert(
                if map_seed.is_some() {
                    "spawn_offset_distribution_unverified"
                } else {
                    "unseeded_spawn_offset_centered"
                }
                .into(),
            );
        }
        Ok(stage)
    }
}

fn roster_warnings(roster: &crate::OperatorPool) -> BTreeSet<String> {
    let mut warnings = BTreeSet::new();
    if !roster.max_base && !roster.omitted.is_empty() {
        warnings.insert("unsupported_roster_members_omitted".into());
    }
    if roster.maxed {
        warnings.insert(
            "满配试算，不是存档：满潜、满信赖、满级一技能及排序最前的满级常规模组。".into(),
        );
    }
    if roster.ops.iter().any(|op| op.member.favor_points.is_some()) {
        warnings.insert("按信赖战斗档位取生命、攻击和防御，关键帧之间线性估算。".into());
    }
    if roster
        .ops
        .iter()
        .any(|op| op.member.module.is_some() || op.member.potential_rank.unwrap_or(0) > 0)
    {
        warnings.insert("已计入潜能与模组的常规固定属性，天赋和模组特效需逐项核对".into());
    }
    warnings
}
