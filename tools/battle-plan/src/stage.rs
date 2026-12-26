mod enemy;
mod route;
mod waves;

use crate::{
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

pub fn frames(seconds: f32) -> Result<u32> {
    ensure!(
        seconds.is_finite() && seconds >= 0.0 && seconds <= (MAX_TIME / FPS) as f32,
        "invalid_time"
    );
    Ok((seconds * FPS as f32).round() as u32)
}

#[derive(Clone, Debug, Serialize)]
pub struct Enemy {
    pub id: String,
    pub hp: i32,
    pub attack: i32,
    pub defense: i32,
    pub res: i32,
    pub interval: u32,
    pub speed: f32,
    pub radius: f32,
    pub block: u8,
    pub life: i32,
    pub effect: Effect,
    pub regeneration: i32,
    pub mass: i32,
    pub taunt: i32,
    pub required_block: u8,
}

#[derive(Clone, Copy, Debug)]
pub enum Timing {
    Travel(u32),
    Wait(u32),
    Play(u32),
    Wave(u32),
    Fragment(u32),
    Jump,
}
#[derive(Clone, Copy, Debug)]
pub struct Node {
    pub cell: u16,
    pub after: Timing,
    pub remaining: u32,
}
#[derive(Debug)]
pub struct Track {
    pub air: bool,
    pub nodes: Vec<Node>,
}
impl Track {
    pub fn duration(&self, enemy: &Enemy) -> u32 {
        self.nodes.iter().fold(0u32, |n, x| {
            n.saturating_add(match x.after {
                Timing::Travel(d) => move_frames(d, enemy),
                Timing::Wait(t) => t,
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
    pub fragment: u32,
    pub track: usize,
    pub enemy: usize,
    pub gate: bool,
}
#[derive(Debug)]
pub struct Wave {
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
    pub enemies: Vec<Enemy>,
    pub tracks: Vec<Track>,
    pub waves: Vec<Wave>,
    pub expected: usize,
    pub warnings: BTreeSet<String>,
    pub max_base: bool,
}

impl Stage {
    pub(crate) fn operator_index(&self, id: &str) -> Option<usize> {
        // 干员池按 ID 从 BTreeMap 生成，关卡规则筛选时保留原顺序。
        self.ops
            .binary_search_by(|op| op.member.id.as_str().cmp(id))
            .ok()
    }

    pub(crate) fn operator(&self, id: &str) -> Result<&Operator> {
        let index = self
            .operator_index(id)
            .with_context(|| format!("本关没有可用干员 {id}"))?;
        Ok(&self.ops[index])
    }

    pub fn load_variant(c: &Catalog, e: &Entry, b: &Budget, variant: Option<u64>) -> Result<Self> {
        if b.should_stop() {
            bail!("interrupted")
        }
        let (row, buf, mut identity) = c.root(e)?;
        let mut warnings = roster_warnings(c, e);
        let mut board = Board::load(row, &mut warnings)?;
        let mut ops = c.roster.ops.clone();
        let rules = Rules::load(e, row, &mut board, &mut ops, &mut warnings)?;
        ensure!(!ops.is_empty(), "no_eligible_operators");
        if !c.roster.max_base
            && ops.iter().any(|op| {
                op.member.skill_level.is_some_and(|l| l > 0)
                    && op.skill.is_none()
                    && op.income.is_none()
            })
        {
            warnings.insert("selected_skill_not_simulated".into());
        }
        let selected = if let Some(index) = variant {
            let deck = crate::variants::Deck::read(c, row, buf, &rules, b)?;
            identity.variant = Some(index);
            warnings.insert("hypothetical_random_variant".into());
            Some(deck.select(index)?)
        } else {
            None
        };
        let mut stage = Self {
            identity,
            code: e.code.clone(),
            name: e.name.clone(),
            board,
            rules,
            ops,
            enemies: Vec::new(),
            tracks: Vec::new(),
            waves: Vec::new(),
            expected: 0,
            warnings,
            max_base: c.roster.max_base,
        };
        waves::load(&mut stage, c, row, buf, selected.as_ref(), b)?;
        Ok(stage)
    }
}

fn roster_warnings(c: &Catalog, e: &Entry) -> BTreeSet<String> {
    let mut warnings = BTreeSet::new();
    if !c.roster.max_base && !c.roster.omitted.is_empty() {
        warnings.insert("unsupported_roster_members_omitted".into());
    }
    if c.roster.maxed {
        warnings.insert(
            "满配试算，不是存档：满潜、满信赖、满级一技能及排序最前的满级常规模组。".into(),
        );
    }
    if c.roster
        .ops
        .iter()
        .any(|op| op.member.favor_points.is_some())
    {
        warnings.insert("按信赖战斗档位取生命、攻击和防御，关键帧之间线性估算。".into());
    }
    if c.roster
        .ops
        .iter()
        .any(|op| op.member.module.is_some() || op.member.potential_rank.unwrap_or(0) > 0)
    {
        warnings.insert(
            "已计入潜能与模组的常规固定属性；不模拟未支持的天赋、模组特效和再部署缩短".into(),
        );
    }
    if e.topic.is_some() {
        warnings.insert("rogue_base_only_no_run_buffs".into());
    }
    warnings
}
