use crate::{
    map::{Board, CARDINAL, HIDDEN},
    roster::{Effect, FPS, Operator, period},
    rules::Rules,
    source::{Catalog, Entry, Identity},
};
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{Package, Record};
use dtnext_plan_stream::Budget;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_TIME: u32 = 4 * 3600 * FPS;
const MAX_SPAWNS: usize = 8192;
const MAX_TRACK: usize = 4096;
const MAX_GEOMETRY: usize = 500_000;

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
fn defined<'a>(r: Record<'a>, k: &str) -> Option<Record<'a>> {
    r.table(k)
        .filter(|f| f.bool("MDefined").unwrap_or_default())
}
fn enemy(
    pkg: &Package,
    row: Record<'_>,
    rules: &Rules,
    id: &str,
    scale: f32,
    warnings: &mut BTreeSet<String>,
) -> Result<Enemy> {
    let reference = row.records("EnemyDbRefs").find(|r| r.str("Id") == Some(id));
    let mut fields = Vec::new();
    if reference.is_none() || reference.is_some_and(|r| r.bool("UseDb").unwrap_or_default()) {
        let target = reference.and_then(|r| r.i64("Level")).unwrap_or_default();
        let list = pkg
            .record_list("enemy_database", "Enemies", id)
            .context("missing_enemy_database_record")?;
        let mut levels = BTreeMap::new();
        for item in list.records() {
            let level = item.i64("Level").unwrap_or_default();
            if level <= target {
                let data = item
                    .table("EnemyData")
                    .context("missing_enemy_level_data")?;
                ensure!(
                    levels.insert(level, data).is_none(),
                    "duplicate_enemy_level"
                );
            }
        }
        ensure!(
            levels.contains_key(&0) && levels.contains_key(&target),
            "missing_enemy_level"
        );
        fields.extend(levels.into_values());
    }
    if let Some(local) = reference.and_then(|r| r.table("OverwrittenData")) {
        fields.push(local)
    }
    ensure!(!fields.is_empty(), "missing_enemy_definition");
    let attr = |k: &str| {
        fields
            .iter()
            .rev()
            .find_map(|r| defined(r.table("Attributes")?, k))
    };
    let outer = |k: &str| fields.iter().rev().find_map(|r| defined(*r, k));
    let int = |k: &str, default: i32| {
        attr(k).map_or(default, |v| v.i64("MValue").unwrap_or_default() as i32)
    };
    let float =
        |k: &str, default: f32| attr(k).map_or(default, |v| v.f32("MValue").unwrap_or_default());
    let hit =
        |k: &str, default: i64| outer(k).map_or(default, |v| v.i64("MValue").unwrap_or_default());
    let prefab = outer("PrefabKey")
        .and_then(|r| r.str("MValue"))
        .unwrap_or(id);
    let book = pkg
        .record("enemy_handbook_table", "EnemyData", id)
        .or_else(|| pkg.record("enemy_handbook_table", "EnemyData", prefab));
    let damage = book.and_then(|r| r.list("DamageType"));
    let damage_type = damage
        .and_then(|d| d.i64(0))
        .and_then(|i| pkg.enum_name("enum__Torappu_EnemyHandBookDamageType", i));
    let atk = int("Atk", 0);
    let mut aspd = float("AttackSpeed", 100.);
    let base = float("BaseAttackTime", 1.);
    let method = hit("ApplyWay", 1);
    let attacks =
        method != 0 && damage_type != Some("NO_DAMAGE") && atk > 0 && aspd > 0. && base > 0.;
    ensure!(damage_type != Some("HEAL"), "support_enemy");
    if attacks && (damage_type.is_none() || damage.is_some_and(|d| d.len() > 1)) {
        warnings.insert("ambiguous_enemy_damage".into());
    }
    if fields.iter().any(|r| {
        r.records("Skills").next().is_some() || r.records("TalentBlackboard").next().is_some()
    }) || book.is_some_and(|r| r.records("AbilityList").next().is_some())
    {
        warnings.insert("enemy_abilities_not_simulated".into());
    }
    if hit("LevelType", 0) >= 2 {
        warnings.insert("boss_phases_not_simulated".into());
    }
    let volume = int("BlockVolume", -1);
    let block = if volume < 0 {
        int("BlockCnt", 1)
    } else {
        volume
    };
    // Only an unconditional, entire handbook assertion is eligible. Do not
    // infer a property from a substring of a conditional ability description.
    let mut required_block = 1u8;
    if let Some(entry) = book {
        for a in entry.records("AbilityList") {
            if a.i64("TextFormat").unwrap_or_default() != 0 {
                continue;
            }
            let Some(text) = a.str("Text") else { continue };
            let threshold = match text.trim_end_matches(['。', '.']) {
                "无法被阻挡" | "不可阻挡" => Some(u8::MAX),
                t => t
                    .strip_prefix("只能被阻挡数大于等于")
                    .and_then(|s| s.strip_suffix("的单位阻挡"))
                    .and_then(|s| s.parse::<u8>().ok())
                    .filter(|n| *n > 1),
            };
            if let Some(n) = threshold {
                required_block = required_block.max(n);
                warnings.insert("handbook_block_inference".into());
            }
        }
    }
    let radius = outer("RangeRadius")
        .and_then(|r| r.f32("MValue"))
        .unwrap_or_default();
    let mut out = Enemy {
        id: id.into(),
        hp: int("MaxHp", 0),
        attack: if attacks { atk } else { 0 },
        defense: int("Def_", 0),
        res: float("MagicResistance", 0.).round() as i32,
        interval: FPS,
        speed: float("MoveSpeed", 1.),
        radius: if method >= 2 { radius.max(0.) } else { 0. },
        block: if block <= 0 || block > 16 {
            u8::MAX
        } else {
            block as u8
        },
        life: hit("LifePointReduce", 1).try_into()?,
        effect: if damage_type == Some("MAGIC") {
            Effect::Arts
        } else {
            Effect::Physical
        },
        regeneration: float("HpRecoveryPerSec", 0.).round() as i32,
        mass: int("MassLevel", 0),
        taunt: int("TauntLevel", 0),
        required_block,
    };
    rules.adjust(&mut out, &mut aspd, warnings)?;
    if attacks {
        ensure!(aspd.is_finite(), "invalid_attack_speed");
        out.interval = period(base, aspd.max(20.))?;
    }
    out.speed = if out.speed > 0. {
        out.speed.max(0.1) * scale
    } else {
        out.speed * scale
    };
    ensure!(
        out.speed.is_finite() && (0.001..=100.0).contains(&out.speed),
        "stationary_or_invalid_enemy"
    );
    ensure!(
        (1..=1_000_000_000).contains(&out.hp)
            && (0..=10_000_000).contains(&out.attack)
            && out.radius.is_finite()
            && (0.0..=1024.0).contains(&out.radius)
            && out.life >= 0,
        "invalid_enemy_stats"
    );
    // A counted bonus target can escape for zero lost life. Still
    // require its defeat for the stricter, zero-leak model certificate.
    if out.life == 0 {
        warnings.insert("bonus_targets_required_for_perfect".into());
    }
    if outer("NotCountInTotal").is_some_and(|r| r.bool("MValue") == Some(true)) {
        bail!("nonstandard_victory_target")
    }
    Ok(out)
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

fn nonzero_vector(rec: Record<'_>, key: &str) -> bool {
    rec.table(key).is_some_and(|v| {
        ["X", "Y"]
            .into_iter()
            .any(|k| v.f32(k).unwrap_or_default().abs() > f32::EPSILON)
    })
}
fn track(
    board: &Board,
    route: Record<'_>,
    warnings: &mut BTreeSet<String>,
    budget: &Budget,
) -> Result<Track> {
    let mode = route.i64("MotionMode").unwrap_or_default();
    ensure!(matches!(mode, 0 | 1), "invalid_motion");
    let air = mode == 1;
    let diag = route.bool("AllowDiagonalMove").unwrap_or_default()
        && !route.bool("VisitEveryTileCenter").unwrap_or_default();
    if route.bool("VisitEveryCheckPoint").unwrap_or(false)
        || route.bool("VisitEveryNodeCenter").unwrap_or(false)
    {
        warnings.insert("checkpoint_arrival_quantized".into());
    }
    let start = board.pos(route, "StartPosition")?;
    let end = board.pos(route, "EndPosition")?;
    let mut nodes = vec![Node {
        cell: start,
        after: Timing::Jump,
        remaining: 0,
    }];
    let mut at = start;
    if nonzero_vector(route, "SpawnOffset") || nonzero_vector(route, "SpawnRandomRange") {
        warnings.insert("spawn_offsets_centered".into());
    }
    let append = |nodes: &mut Vec<Node>, from, to| {
        for (cell, d) in board.path(from, to, air, diag, budget)? {
            nodes.push(Node {
                cell,
                after: Timing::Travel(d),
                remaining: 0,
            });
        }
        Ok::<_, anyhow::Error>(())
    };
    for p in route.records("Checkpoints") {
        if budget.should_stop() {
            bail!("interrupted")
        }
        let kind = p.i64("Type").unwrap_or_default();
        if nonzero_vector(p, "ReachOffset") || p.f32("ReachDistance").unwrap_or_default() != 0. {
            warnings.insert("checkpoint_offsets_centered".into());
        }
        let n = frames(p.f32("Time").unwrap_or_default())?;
        match kind {
            0 => {
                let next = board.pos(p, "Position")?;
                ensure!(at != HIDDEN, "movement_while_hidden");
                append(&mut nodes, at, next)?;
                at = next;
            }
            1..=4 => {
                let after = match kind {
                    1 => Timing::Wait(n),
                    2 => Timing::Play(n),
                    3 => Timing::Fragment(n),
                    _ => Timing::Wave(n),
                };
                nodes.push(Node {
                    cell: at,
                    after,
                    remaining: 0,
                });
            }
            5 | 6 => {
                at = if kind == 5 {
                    HIDDEN
                } else {
                    board.pos(p, "Position")?
                };
                nodes.push(Node {
                    cell: at,
                    after: Timing::Jump,
                    remaining: 0,
                });
            }
            _ => bail!("dynamic_checkpoint"),
        }
        ensure!(nodes.len() <= MAX_TRACK, "route_too_large");
    }
    ensure!(at != HIDDEN, "unpaired_teleport");
    append(&mut nodes, at, end)?;
    ensure!(
        nodes.len() > 1 && nodes.len() <= MAX_TRACK,
        "empty_or_excessive_route"
    );
    let mut remaining = 0;
    for n in nodes.iter_mut().rev() {
        n.remaining = remaining;
        if let Timing::Travel(d) = n.after {
            remaining += d
        }
    }
    ensure!(remaining > 0, "stationary_target");
    Ok(Track { air, nodes })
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
        self.ops.binary_search_by(|op| op.member.id.as_str().cmp(id)).ok()
    }

    pub(crate) fn operator(&self, id: &str) -> Result<&Operator> {
        let index = self.operator_index(id).with_context(|| format!("本关没有可用干员 {id}"))?;
        Ok(&self.ops[index])
    }

    pub fn load_variant(c: &Catalog, e: &Entry, b: &Budget, variant: Option<u64>) -> Result<Self> {
        if b.should_stop() {
            bail!("interrupted")
        }
        let (row, buf, mut identity) = c.root(e)?;
        let mut warnings = BTreeSet::new();
        if !c.roster.max_base && !c.roster.omitted.is_empty() {
            warnings.insert("unsupported_roster_members_omitted".into());
        }
        if c.roster.maxed {
            warnings.insert("满配试算，不是存档：满潜、满信赖、满级一技能及排序最前的满级常规模组。".into());
        }
        if c.roster.ops.iter().any(|op|op.member.favor_points.is_some()) {
            warnings.insert("按信赖战斗档位取生命、攻击和防御，关键帧之间线性估算。".into());
        }
        if c.roster.ops.iter().any(|op| op.member.module.is_some() || op.member.potential_rank.unwrap_or(0) > 0) {
            warnings.insert("已计入潜能与模组的常规固定属性；不模拟未支持的天赋、模组特效和再部署缩短".into());
        }
        if e.topic.is_some() {
            warnings.insert("rogue_base_only_no_run_buffs".into());
        }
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
        if row.records("Branches").next().is_some() {
            warnings.insert("conditional_branches_not_simulated".into());
        }
        let scale = row
            .table("Options")
            .and_then(|v| v.f32("MoveMultiplier"))
            .context("missing_move_multiplier")?;
        let mut tracks = Vec::new();
        let mut waves = Vec::new();
        let mut enemies = Vec::new();
        let mut types = BTreeMap::new();
        let mut paths = BTreeMap::new();
        let mut expected = 0;
        let mut geom = 0;
        let mut schedule = row.records("Waves").peekable();
        while let Some(w) = schedule.next() {
            let mut spawns = vec![];
            let mut cursor = frames(w.f32("PreDelay").unwrap_or_default())?;
            for (fi, frag) in w.records("Fragments").enumerate() {
                let start = cursor
                    .checked_add(frames(frag.f32("PreDelay").unwrap_or_default())?)
                    .context("wave_time_overflow")?;
                cursor = start;
                for (ai, a) in frag.records("Actions").enumerate() {
                    if b.should_stop() {
                        bail!("interrupted")
                    }
                    let params = c.layout.flags(buf, a)?;
                    if let Some(group) = params.hidden
                        && !rules.hidden.get(group).copied().unwrap_or_default()
                    {
                        continue;
                    }
                    if params.random {
                        let valid = selected.as_ref().context("random_spawn_group")?;
                        if !valid.contains(&(waves.len(), fi, ai)) {
                            continue;
                        }
                        // Empty keys are published choices too. They select a
                        // no-spawn branch, not an enemy with a guessed ID.
                        if a.i64("ActionType").unwrap_or_default() == 0
                            && a.str("Key").unwrap_or_default().is_empty()
                        {
                            warnings.insert("blank_spawn_as_empty_choice".into());
                            continue;
                        }
                    }
                    let count = usize::try_from(a.i64("Count").unwrap_or_default())?;
                    ensure!(count <= MAX_SPAWNS, "too_many_spawns");
                    let delay = frames(a.f32("PreDelay").unwrap_or_default())?;
                    let gap = frames(a.f32("Interval").unwrap_or_default())?;
                    let first = start.saturating_add(delay);
                    let last =
                        first.saturating_add(gap.saturating_mul(count.saturating_sub(1) as u32));
                    ensure!(last <= MAX_TIME, "wave_schedule_too_long");
                    cursor = cursor.max(last);
                    match a.i64("ActionType").unwrap_or_default() {
                        0 => {}
                        1 | 2 | 4 | 5 | 7 | 11 | 13 => continue,
                        6 | 8 | 10 => {
                            warnings.insert("scripted_devices_not_simulated".into());
                            continue;
                        }
                        _ => bail!("interactive_action"),
                    }
                    ensure!(
                        count > 0 && expected + count <= MAX_SPAWNS,
                        "invalid_spawn_count"
                    );
                    ensure!(!params.block, "blocking_fragment");
                    ensure!(!params.unharmful, "protected_or_unharmful_target");
                    ensure!(
                        a.bool("ManagedByScheduler").unwrap_or_default() && !params.nonstandard,
                        "nonstandard_spawn"
                    );
                    let key = a.str("Key").context("missing_enemy")?;
                    let id = rules.replace.get(key).map_or(key, |s| s.as_str());
                    let enemy_key = if let Some(&n) = types.get(id) {
                        n
                    } else {
                        let n = enemies.len();
                        enemies.push(enemy(&c.pkg, row, &rules, id, scale, &mut warnings)?);
                        types.insert(id.to_string(), n);
                        n
                    };
                    let (index, extra) = c.layout.route(buf, a)?;
                    let path_key = if let Some(&n) = paths.get(&(index, extra)) {
                        n
                    } else {
                        let r = row
                            .list(if extra { "ExtraRoutes" } else { "Routes" })
                            .and_then(|r| r.table(index))
                            .context("missing_route")?;
                        let path = track(&board, r, &mut warnings, b)?;
                        geom += path.nodes.len();
                        ensure!(geom <= MAX_GEOMETRY, "geometry_too_large");
                        let n = tracks.len();
                        tracks.push(path);
                        paths.insert((index, extra), n);
                        n
                    };
                    for i in 0..count {
                        spawns.push(Spawn {
                            ordinal: expected,
                            tick: first + gap * i as u32,
                            fragment: start,
                            track: path_key,
                            enemy: enemy_key,
                            gate: params.gate,
                        });
                        expected += 1;
                    }
                }
            }
            let wait = w.f32("MaxTimeWaitingForNextWave").unwrap_or(-1.);
            let max_wait = if wait >= 0.0 {
                Some(frames(wait)?)
            } else {
                None
            };
            let delay = w.f32("PostDelay").unwrap_or_default();
            let post = if delay == -1.0 {
                ensure!(schedule.peek().is_none(), "interactive_wave_gate");
                warnings.insert("terminal_delay_sentinel".into());
                0
            } else {
                frames(delay)?
            };
            spawns.sort_by_key(|s| (s.tick, s.ordinal));
            waves.push(Wave {
                spawns,
                earliest: cursor,
                max_wait,
                post,
            });
        }
        ensure!(expected > 0, "no_static_spawns");
        Ok(Self {
            identity,
            code: e.code.clone(),
            name: e.name.clone(),
            board,
            rules,
            ops,
            enemies,
            tracks,
            waves,
            expected,
            warnings,
            max_base: c.roster.max_base,
        })
    }
}
