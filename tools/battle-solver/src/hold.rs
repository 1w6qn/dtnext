use crate::level::Geometry;
use crate::model::{Cell, Deploy, Direction, Placement};
use crate::roster::Operator;
use crate::simulation::attack_cells;
use dtnext_data::{Package, Record};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Open,
    Block,
    Damage,
    Heal,
    Shield,
}

const JOBS: [Job; 5] = [Job::Open, Job::Block, Job::Damage, Job::Heal, Job::Shield];

fn has(text: &str, terms: &[&str]) -> bool {
    terms.iter().any(|term| text.contains(term))
}

fn board(row: Option<Record<'_>>) -> BTreeMap<&str, f64> {
    row.and_then(|r| r.list("Blackboard"))
        .into_iter()
        .flat_map(|b| (0..b.len()).filter_map(move |i| b.table(i)))
        .filter_map(|r| Some((r.str("Key")?, f64::from(r.f32("Value")?))))
        .collect()
}

fn unlocked<'a>(bundle: Record<'a>, op: &Operator) -> Option<Record<'a>> {
    let list = bundle.list("Candidates")?;
    (0..list.len())
        .rev()
        .filter_map(|i| list.table(i))
        .find(|r| {
            let unlock = r.table("UnlockCondition");
            let rank = (
                unlock.and_then(|r| r.i64("Phase")).unwrap_or(0),
                unlock.and_then(|r| r.i64("Level")).unwrap_or(1),
            );
            (i64::from(op.phase), i64::from(op.level)) >= rank
                && i64::from(op.potential_rank) >= r.i64("RequiredPotentialRank").unwrap_or(0)
        })
}

struct Kit {
    score: [f64; 5],
    shape: usize,
    income: f64,
    air: bool,
    accepts_healing: bool,
}

struct Opposition {
    defense: f64,
    res: f64,
    attack: f64,
    horizon: f64,
    fire: bool,
}

fn kit(pkg: &Package, op: &Operator, enemy: &Opposition, shape: usize) -> Kit {
    let ch = match op.tmpl_id.as_deref().filter(|s| *s != op.char_id) {
        Some(form) => pkg.record("char_patch_table", "PatchChars", form),
        None => pkg.record("character_table", "Characters", &op.char_id),
    };
    let trait_row = ch
        .and_then(|r| r.table("Trait"))
        .and_then(|r| unlocked(r, op));
    let trait_text = trait_row
        .and_then(|r| r.str("OverrideDescripton"))
        .filter(|s| !s.is_empty())
        .or_else(|| ch.and_then(|r| r.str("Description")))
        .unwrap_or_default();
    let skill = op
        .skill_id
        .as_deref()
        .and_then(|s| pkg.record("skill_table", "Skills", s))
        .and_then(|s| s.list("Levels"))
        .and_then(|l| l.table(usize::try_from(op.skill_level - 1).ok()?));
    let text = skill.and_then(|s| s.str("Description")).unwrap_or_default();
    let values = board(skill);
    let get = |keys: &[&str], default| {
        keys.iter()
            .find_map(|k| values.get(k).copied())
            .unwrap_or(default)
    };
    let sub = op.sub_profession.as_str();
    let interval = op.attack_interval.max(0.1);
    let sp = skill.and_then(|r| r.table("SpData"));
    let sp_time = match sp.and_then(|r| r.i64("SpType")) {
        Some(2) => interval * 1.25,
        Some(4) => interval * 2.0,
        _ => 1.0,
    };
    let charge = sp.and_then(|r| r.i64("SpCost")).unwrap_or(0) as f64 * sp_time;
    let initial = sp.and_then(|r| r.i64("InitSp")).unwrap_or(0) as f64 * sp_time;
    let duration = skill
        .and_then(|r| r.f32("Duration"))
        .map(f64::from)
        .unwrap_or(0.0)
        .max(interval);
    let passive = skill.is_some() && skill.and_then(|r| r.i64("SkillType")).unwrap_or(0) == 0;
    let opening_only = passive && has(text, &["部署后", "部署时", "部署完成", "登场后"]);
    let permanent = has(text, &["持续时间无限", "持续时间不限", "持续时间为无限"]);
    let uptime = if skill.is_none() {
        0.0
    } else if opening_only {
        (get(&["duration"], duration) / enemy.horizon).clamp(0.0, 1.0)
    } else if passive {
        1.0
    } else if permanent {
        (1.0 - (charge - initial).max(0.0) / enemy.horizon).clamp(0.0, 1.0)
    } else {
        duration / (charge + duration)
    };
    let uptime = values
        .get("skill_max_trigger_time")
        .filter(|n| **n > 0.0)
        .map_or(uptime, |n| uptime.min(n * duration / enemy.horizon));
    let self_loss =
        has(
            text,
            &[
                "逐渐流失生命",
                "生命逐渐流失",
                "生命值逐渐流失",
                "自动撤退",
                "强制撤退",
            ],
        ) || (text.contains("流失") && text.contains("每秒") && text.contains("最大生命"));
    let dependent = matches!(
        sub,
        "executor"
            | "merchant"
            | "dollkeeper"
            | "summoner"
            | "traper"
            | "artificer"
            | "tactician"
            | "geek"
    ) || self_loss
        || text.contains("<$ba.binding>")
        || (text.contains("首次部署") && has(text, &["离场", "再部署"]))
        || opening_only;
    let accepts_healing = !has(
        trait_text,
        &[
            "无法被友方角色治疗",
            "不成为其他角色的治疗目标",
            "无法被其他角色治疗",
        ],
    );
    let attack_bonus = 1.0 + get(&["atk", "attack@atk"], 0.0);
    let finisher = text
        .split_once("技能结束时")
        .is_some_and(|(during, end)| !during.contains("atk_scale") && end.contains("atk_scale"));
    let attack_scale = get(&["atk_scale", "attack@atk_scale"], 1.0).clamp(0.1, 7.0);
    let scale = if finisher { 1.0 } else { attack_scale };
    let skill_hits = get(&["times", "attack@times", "attack@cnt"], 1.0).clamp(1.0, 8.0);
    let speed = (1.0 + get(&["attack_speed"], 0.0) / op.attack_speed.max(1.0)).clamp(0.3, 3.0);
    let damage = |atk: f64, arts: bool, pure: bool| {
        if pure {
            atk
        } else if arts {
            atk * (1.0 - enemy.res / 100.0).clamp(0.05, 1.0)
        } else {
            (atk - enemy.defense).max(0.05 * atk)
        }
    };
    let skill_arts = op.arts || text.contains("法术伤害");
    let hit = damage(op.atk, op.arts, false);
    let boosted = damage(
        op.atk * attack_bonus * scale,
        skill_arts,
        text.contains("真实伤害"),
    );
    let mut area: f64 = if has(
        trait_text,
        &["群体", "所有敌人", "跳跃", "阻挡的所有", "攻击到的所有"],
    ) {
        1.8
    } else {
        1.0
    };
    if matches!(
        sub,
        "centurion" | "reaper" | "spreadshooter" | "splashcaster" | "blastcaster"
    ) {
        area = area.max(1.65);
    }
    let skill_area = get(&["max_target", "attack@max_target", "attack@max_cnt"], 1.0)
        .max(if has(text, &["所有敌人", "群体", "周围的敌人"]) {
            2.5
        } else {
            1.0
        })
        .clamp(1.0, 5.0);
    let pauses_attack = has(
        text,
        &["停止攻击", "不再攻击", "不进行攻击", "攻击变为治疗"],
    );
    let dps = ((if op.can_attack {
        hit * area * (1.0 - uptime)
    } else {
        0.0
    }) + if !pauses_attack
        && !op.heals
        && (op.can_attack || matches!(sub, "phalanx" | "librator"))
    {
        boosted * (0.55 * skill_area + 0.45 * area) * skill_hits * speed * uptime
    } else {
        0.0
    }) / interval
        + if finisher && op.can_attack {
            damage(op.atk * attack_scale, skill_arts, false) / (charge + duration)
        } else {
            0.0
        };
    let mut regen = get(&["hp_recovery_per_sec"], 0.0) * uptime;
    let mut self_heal = false;
    let mut aura_res = 0.0_f64;
    if let Some(talents) = ch.and_then(|r| r.list("Talents")) {
        for row in (0..talents.len())
            .filter_map(|i| talents.table(i))
            .filter_map(|r| unlocked(r, op))
        {
            let desc = row.str("Description").unwrap_or("");
            let b = board(Some(row));
            if op.heals && desc.contains("法术抗性") && has(desc, &["友方", "友军", "队友"])
            {
                aura_res += b.get("magic_resistance").copied().unwrap_or(0.0).max(0.0);
            }
            if has(desc, &["自身", "自己"]) && has(desc, &["生命", "治疗"]) {
                self_heal = true;
                regen += b.get("hp_recovery_per_sec").copied().unwrap_or(0.0)
                    + op.hp
                        * b.get("hp_recovery_per_sec_by_max_hp_ratio")
                            .copied()
                            .unwrap_or(0.0);
            }
        }
    }
    let guardian = sub == "guardian" && has(text, &["治疗", "回复生命", "恢复生命"]);
    let healing = if op.heals {
        let multi = if sub == "ringhealer" || has(trait_text, &["同时恢复", "同时治疗", "多名友方"])
        {
            1.65
        } else {
            1.0
        };
        let treatment = op.atk / interval * (1.0 + (attack_bonus * speed - 1.0) * uptime) * multi;
        if enemy.fire {
            let skill_res = get(&["magic_resistance"], 0.0).max(0.0);
            let extra_res = if text.contains("{magic_resistance:0%}") {
                skill_res * aura_res
            } else {
                skill_res
            };
            let barrier = if text.contains("屏障") && text.contains("法术") {
                op.atk * scale / (charge + interval)
            } else {
                0.0
            };
            let dodge = if text.contains("法术闪避") {
                get(&["prob"], 0.0) * uptime
            } else {
                0.0
            };
            let incoming = (1.0 - (aura_res + extra_res * uptime) / 100.0).clamp(0.25, 1.0)
                * (1.0 - dodge).clamp(0.5, 1.0);
            (treatment + multi * barrier) / incoming
        } else {
            treatment
        }
    } else if guardian {
        op.atk * get(&["heal_scale", "attack@heal_scale"], 1.0) / (charge + duration).max(interval)
    } else if sub == "incantationmedic" {
        dps * 0.35
    } else {
        0.0
    };
    let armor = op.def * (1.0 + get(&["def"], 0.0).max(0.0) * uptime);
    let bulk = op.hp * (1.0 + get(&["max_hp"], 0.0).max(0.0) * uptime);
    let physical = bulk / (enemy.attack - armor).max(enemy.attack * 0.12).max(1.0);
    let arts_bulk = bulk / (1.0 - op.res / 100.0).clamp(0.12, 1.0);
    let sustain = 1.0
        + 0.30 * f64::from(self_heal || guardian || sub == "reaper")
        + (regen / enemy.attack.max(1.0)).clamp(0.0, 0.4);
    let block = f64::from(op.block.max(0));
    let ground = op.placement != Placement::Ranged && block >= 1.0 && sub != "librator";
    let block_value = if ground {
        (1.0 + block.min(4.0)).powf(0.68)
            * physical.sqrt()
            * sustain
            * (1.0 + (dps / enemy.attack.max(1.0)).min(3.0) * 0.85)
            * if sub == "bearer" { 0.50 } else { 1.0 }
    } else {
        0.0
    };
    let generates = has(text, &["获得", "回复", "恢复"]) && text.contains("部署费用");
    let income = if generates {
        get(&["cost", "value"], 0.0).max(0.0) / (charge + duration).max(interval)
    } else {
        0.0
    };
    let open = if ground && op.profession == "PIONEER" && (income > 0.0 || block >= 2.0) {
        block_value * (1.0 + income.sqrt()) / f64::from(op.cost.max(1)).sqrt()
            * if block < 2.0 { 0.46 } else { 1.0 }
    } else {
        0.0
    };
    let shield = arts_bulk.sqrt()
        * sustain
        * (1.0 + 0.20 * block.min(3.0))
        * (1.0 + 0.35 * (dps / enemy.attack.max(1.0)).min(2.0));
    let score = if dependent {
        [0.0; 5]
    } else {
        [
            open,
            block_value,
            dps.max(0.0) * (1.0 + 0.08 * op.range.len() as f64).sqrt(),
            healing,
            shield,
        ]
    };
    Kit {
        score,
        shape,
        income,
        air: op.hits_air,
        accepts_healing,
    }
}

#[derive(Default)]
struct Gate {
    first: f64,
    ground: f64,
    air: f64,
    traffic: BTreeMap<Cell, [f64; 2]>,
}

fn gates(map: &Geometry) -> Vec<Gate> {
    let mut exits = BTreeMap::<Cell, Gate>::new();
    for lane in &map.routes {
        let Some(&end) = lane.cells.last() else {
            continue;
        };
        let gate = exits.entry(end).or_insert_with(|| Gate {
            first: f64::INFINITY,
            ..Default::default()
        });
        let weight = (lane.count as f64).sqrt() * lane.hp.max(1.0).sqrt().sqrt();
        if lane.flying {
            gate.air += weight;
        } else {
            gate.ground += weight;
            gate.first = gate.first.min(lane.first_arrival);
        }
        let mut latest = BTreeMap::new();
        for (i, &cell) in lane.cells.iter().enumerate() {
            latest.insert(cell, i);
        }
        for (cell, i) in latest {
            let progress = i as f64 / lane.cells.len().saturating_sub(1).max(1) as f64;
            gate.traffic.entry(cell).or_default()[usize::from(lane.flying)] +=
                weight * (0.18 + 0.82 * progress.powi(2));
        }
    }
    let mut out: Vec<_> = exits.into_values().collect();
    out.sort_by(|a, b| {
        a.first
            .total_cmp(&b.first)
            .then_with(|| b.ground.total_cmp(&a.ground))
    });
    out
}

struct Site {
    cell: Cell,
    direction: Direction,
    range: Vec<Cell>,
    block: Vec<f64>,
    fire: Vec<[f64; 2]>,
    corridors: Vec<usize>,
}

struct Member {
    deploy: Deploy,
    site: usize,
    job: Job,
    gate: usize,
}

pub struct HoldPool<'a> {
    roster: &'a [Operator],
    map: &'a Geometry,
    gates: Vec<Gate>,
    kits: Vec<Kit>,
    sites: Vec<Vec<Site>>,
    pool: [Vec<usize>; 5],
}

fn noise(mut key: u64) -> f64 {
    key = (key ^ (key >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    key = (key ^ (key >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((key ^ (key >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

impl<'a> HoldPool<'a> {
    pub fn new(pkg: &Package, map: &'a Geometry, roster: &'a [Operator]) -> Self {
        let gates = gates(map);
        let mut atk = BTreeMap::<String, f64>::new();
        let mut total_atk = 0.0;
        let mut samples = 0.0;
        for lane in &map.routes {
            for id in &lane.enemies {
                let power = *atk.entry(id.clone()).or_insert_with(|| {
                    pkg.record_list("enemy_database", "Enemies", id)
                        .and_then(|l| l.table(0))
                        .and_then(|r| r.table("EnemyData"))
                        .and_then(|r| r.table("Attributes"))
                        .and_then(|r| r.table("Atk"))
                        .and_then(|r| r.i64("MValue"))
                        .unwrap_or(0) as f64
                });
                if power > 0.0 {
                    let weight = lane.count as f64 / lane.enemies.len() as f64;
                    total_atk += weight * power;
                    samples += weight;
                }
            }
        }
        let count = map.routes.iter().map(|l| l.count).sum::<usize>().max(1) as f64;
        let opposition = Opposition {
            defense: map
                .routes
                .iter()
                .map(|l| l.def * l.count as f64)
                .sum::<f64>()
                / count,
            res: map
                .routes
                .iter()
                .map(|l| l.res * l.count as f64)
                .sum::<f64>()
                / count,
            attack: (total_atk / samples.max(1.0)).max(1.0),
            horizon: map
                .routes
                .iter()
                .map(|l| l.first_arrival)
                .filter(|s| s.is_finite())
                .fold(1.0, f64::max),
            fire: !map.fire_corridors.is_empty(),
        };
        let mut sites = Vec::new();
        let mut shapes = BTreeMap::new();
        let mut kits = Vec::new();
        for (i, op) in roster.iter().enumerate() {
            let shape = *shapes
                .entry((op.placement as u8, op.range.clone()))
                .or_insert_with(|| {
                    let mut places = Vec::new();
                    for &(cell, placement) in &map.tiles {
                        if !placement.accepts(op.placement) {
                            continue;
                        }
                        let mut orientations = BTreeSet::new();
                        for direction in Direction::ALL {
                            let mut range: Vec<_> = attack_cells(
                                op,
                                Deploy {
                                    operator: i,
                                    cell,
                                    direction,
                                },
                            )
                            .collect();
                            range.sort_unstable();
                            if !orientations.insert(range.clone()) {
                                continue;
                            }
                            let block = gates
                                .iter()
                                .map(|g| {
                                    g.traffic.get(&cell).map_or(0.0, |p| p[0]) / g.ground.max(1.0)
                                })
                                .collect();
                            let fire = gates
                                .iter()
                                .map(|g| {
                                    let mut pair = [0.0, 0.0];
                                    for covered in &range {
                                        if let Some(traffic) = g.traffic.get(covered) {
                                            pair[0] += traffic[0];
                                            pair[1] += traffic[1];
                                        }
                                    }
                                    [pair[0] / g.ground.max(1.0), pair[1] / g.air.max(1.0)]
                                })
                                .collect();
                            let corridors = map
                                .fire_corridors
                                .iter()
                                .enumerate()
                                .filter(|(_, c)| c.blockers.contains(&cell))
                                .map(|(idx, _)| idx)
                                .collect();
                            places.push(Site {
                                cell,
                                direction,
                                range,
                                block,
                                fire,
                                corridors,
                            });
                        }
                    }
                    let idx = sites.len();
                    sites.push(places);
                    idx
                });
            kits.push(kit(pkg, op, &opposition, shape));
        }
        let pool = JOBS.map(|job| {
            let role = job as usize;
            let mut candidates: Vec<_> = (0..roster.len())
                .filter(|&i| {
                    kits[i].score[role] > 0.0
                        && !map.excluded.contains(&roster[i].char_id)
                        && f64::from(roster[i].cost) <= map.max_dp
                })
                .collect();
            candidates.sort_by(|&a, &b| kits[b].score[role].total_cmp(&kits[a].score[role]));
            let mut unique = BTreeSet::new();
            candidates
                .into_iter()
                .filter(|&i| unique.insert(&roster[i].char_id))
                .take(24)
                .collect()
        });
        Self {
            roster,
            map,
            gates,
            kits,
            sites,
            pool,
        }
    }

    fn site(&self, member: &Member) -> &Site {
        &self.sites[self.kits[member.deploy.operator].shape][member.site]
    }

    fn protected(&self, team: &[Member], corridor: usize) -> Option<(i32, f64)> {
        team.iter()
            .filter(|m| self.site(m).corridors.contains(&corridor))
            .min_by_key(|m| m.deploy.cell.col)
            .map(|m| {
                (
                    m.deploy.cell.col,
                    self.kits[m.deploy.operator].score[Job::Shield as usize],
                )
            })
    }

    fn choose(
        &self,
        team: &[Member],
        job: Job,
        gate: usize,
        variant: usize,
        seed: u64,
    ) -> Option<Member> {
        let role = job as usize;
        let mut best: Option<(f64, Member)> = None;
        let first = self.gates[gate].first;
        let corridor_front: Vec<_> = (0..self.map.fire_corridors.len())
            .map(|c| self.protected(team, c))
            .collect();
        let max_wait = self
            .map
            .fire_corridors
            .iter()
            .map(|c| c.weight)
            .fold(1.0, f64::max);
        let total = self.pool[role]
            .first()
            .map(|&i| self.kits[i].score[role])
            .unwrap_or(1.0);
        for &i in &self.pool[role] {
            let op = &self.roster[i];
            if team
                .iter()
                .any(|m| self.roster[m.deploy.operator].char_id == op.char_id)
            {
                continue;
            }
            let k = &self.kits[i];
            let efficiency = k.score[role] / total;
            let payable = ((f64::from(op.cost) - self.map.initial_dp).max(0.0)
                * self.map.dp_interval.max(0.0))
                / first.max(1.0);
            for (n, site) in self.sites[k.shape].iter().enumerate() {
                if team.iter().any(|m| m.deploy.cell == site.cell) {
                    continue;
                }
                let target = site.fire[gate][0]
                    + if k.air {
                        site.fire[gate][1] * 0.65
                    } else {
                        0.0
                    };
                let cross = site
                    .fire
                    .iter()
                    .map(|p| p[0] + if k.air { 0.65 * p[1] } else { 0.0 })
                    .sum::<f64>();
                let covered = |cell: Cell| site.range.binary_search(&cell).is_ok();
                let medics = team
                    .iter()
                    .filter(|m| {
                        m.job == Job::Heal && self.site(m).range.binary_search(&site.cell).is_ok()
                    })
                    .count();
                let support = team
                    .iter()
                    .filter(|m| covered(m.deploy.cell))
                    .map(|m| {
                        if self.kits[m.deploy.operator].accepts_healing {
                            if matches!(m.job, Job::Block | Job::Open | Job::Shield) {
                                1.6
                            } else {
                                1.0
                            }
                        } else {
                            0.0
                        }
                    })
                    .sum::<f64>();
                let shelter: f64 = site
                    .corridors
                    .iter()
                    .map(|&c| {
                        let front = corridor_front[c];
                        let replace = front.is_some_and(|(col, strength)| {
                            site.cell.col < col && k.score[Job::Shield as usize] > strength * 1.18
                        });
                        (if front.is_none() {
                            1.0
                        } else if replace {
                            0.55
                        } else {
                            0.0
                        }) * self.map.fire_corridors[c].weight
                            / max_wait
                    })
                    .sum();
                let protects_anchor = team
                    .iter()
                    .filter(|m| matches!(m.job, Job::Block | Job::Open) && covered(m.deploy.cell))
                    .count() as f64;
                let value = match job {
                    Job::Open | Job::Block if site.block[gate] > 0.0 => {
                        site.block[gate].powf(1.7)
                            * (1.0 + 0.08 * target + 0.14 * shelter + 0.15 * medics as f64)
                            / (1.0
                                + if team.is_empty() {
                                    payable * 1.6
                                } else {
                                    0.25 * payable
                                })
                    }
                    Job::Damage if cross > 0.0 => {
                        (0.55 * target + 0.45 * cross + 1.35 * protects_anchor + 0.18 * shelter)
                            / (1.0
                                + if team.len() <= 2 {
                                    payable * 0.8
                                } else {
                                    payable * 0.25
                                })
                    }
                    Job::Heal if support > 0.0 => {
                        let waiting_rows = self
                            .map
                            .fire_corridors
                            .iter()
                            .filter(|c| c.blockers.iter().any(|&p| covered(p)))
                            .count() as f64;
                        let uncovered = team
                            .iter()
                            .filter(|m| {
                                covered(m.deploy.cell)
                                    && self.kits[m.deploy.operator].accepts_healing
                                    && !team.iter().any(|h| {
                                        h.job == Job::Heal
                                            && self
                                                .site(h)
                                                .range
                                                .binary_search(&m.deploy.cell)
                                                .is_ok()
                                    })
                            })
                            .count();
                        support + 1.2 * uncovered as f64 + 0.30 * waiting_rows + 0.15 * shelter
                    }
                    Job::Shield if shelter > 0.0 => {
                        shelter
                            * (1.0 + 0.60 * medics as f64)
                            * (1.0
                                + 0.08 * cross
                                + 0.45 * site.block.iter().copied().fold(0.0, f64::max))
                    }
                    _ => continue,
                };
                let key = seed
                    ^ (i as u64).wrapping_mul(0x9e3779b97f4a7c15)
                    ^ (n as u64).wrapping_mul(0x94d049bb133111eb);
                let jitter = if variant == 0 {
                    1.0
                } else {
                    0.83 + noise(key) * 0.34
                };
                let score = efficiency * value * jitter;
                if best.as_ref().map_or(true, |(s, _)| score > *s) {
                    best = Some((
                        score,
                        Member {
                            deploy: Deploy {
                                operator: i,
                                cell: site.cell,
                                direction: site.direction,
                            },
                            site: n,
                            job,
                            gate,
                        },
                    ));
                }
            }
        }
        best.map(|(_, member)| member)
    }

    pub fn propose(&self, iteration: usize, max_squad: usize, seed: u64) -> Vec<Deploy> {
        if self.gates.is_empty() {
            return Vec::new();
        }
        let cap = max_squad.min(self.map.deploy_limit);
        let variant = iteration % 6;
        let seed = seed ^ (iteration as u64).wrapping_mul(0x9e3779b97f4a7c15);
        let ground: Vec<_> = self
            .gates
            .iter()
            .enumerate()
            .filter(|(_, g)| g.ground > 0.0)
            .map(|(i, _)| i)
            .collect();
        let primary = ground.first().copied().unwrap_or(0);
        let mut team = Vec::new();
        let add = |team: &mut Vec<Member>, job, gate| {
            if team.len() == cap {
                return false;
            }
            let next = self.choose(
                team,
                job,
                gate,
                iteration,
                seed ^ (team.len() as u64).rotate_left(37),
            );
            if let Some(m) = next {
                team.push(m);
                true
            } else {
                false
            }
        };
        for (n, &gate) in ground.iter().take(cap.div_ceil(2)).enumerate() {
            if team
                .iter()
                .any(|m| self.site(m).block[gate] > 0.70 && matches!(m.job, Job::Open | Job::Block))
            {
                continue;
            }
            if n > 0 || !matches!(variant, 0 | 2 | 4) || !add(&mut team, Job::Open, gate) {
                add(&mut team, Job::Block, gate);
            }
        }
        add(&mut team, Job::Damage, primary);
        if variant == 3 {
            add(&mut team, Job::Damage, (primary + 1) % self.gates.len());
        }
        add(&mut team, Job::Heal, primary);
        let other = ground.get(1).copied().unwrap_or(primary);
        if cap.saturating_sub(team.len()) > 1 {
            add(&mut team, Job::Damage, other);
        }
        while team.len() < cap {
            let unprotected = self
                .map
                .fire_corridors
                .iter()
                .enumerate()
                .any(|(i, _)| self.protected(&team, i).is_none());
            let medics = team.iter().filter(|m| m.job == Job::Heal).count();
            let exposed = team
                .iter()
                .filter(|m| {
                    self.kits[m.deploy.operator].accepts_healing
                        && !team.iter().any(|h| {
                            h.job == Job::Heal
                                && self.site(h).range.binary_search(&m.deploy.cell).is_ok()
                        })
                })
                .count();
            let gate = team.len() % self.gates.len();
            if medics < 2 && exposed >= 3 && add(&mut team, Job::Heal, gate) {
                continue;
            }
            if unprotected && add(&mut team, Job::Shield, gate) {
                continue;
            }
            if !add(&mut team, Job::Damage, gate) && !add(&mut team, Job::Block, gate) {
                break;
            }
        }
        self.order(team, variant)
    }

    fn order(&self, mut planned: Vec<Member>, variant: usize) -> Vec<Deploy> {
        let mut field = Vec::new();
        let mut dp = self.map.initial_dp;
        let mut time = 0.0;
        let mut rate = if self.map.dp_interval > 0.0 {
            1.0 / self.map.dp_interval
        } else {
            0.0
        };
        let mut gates_held = BTreeSet::new();
        while !planned.is_empty() {
            let mut best: Option<(f64, usize, f64)> = None;
            for (i, m) in planned.iter().enumerate() {
                let cost = f64::from(self.roster[m.deploy.operator].cost);
                if cost > dp && rate <= 0.0 {
                    continue;
                }
                let wait = (cost - dp).max(0.0) / rate.max(f64::EPSILON);
                let entry = time + wait;
                let remaining = (dp + wait * rate).min(self.map.max_dp) - cost;
                let mut collision: f64 = 0.0;
                for (j, block) in planned.iter().enumerate() {
                    if matches!(block.job, Job::Open | Job::Block)
                        && j != i
                        && !gates_held.contains(&block.gate)
                    {
                        let blocker_cost = f64::from(self.roster[block.deploy.operator].cost);
                        let due = self.gates[block.gate].first;
                        let arrival =
                            entry + (blocker_cost - remaining).max(0.0) / rate.max(f64::EPSILON);
                        collision = collision.max((arrival / due.max(1.0) - 0.72).max(0.0));
                    }
                }
                let priority = match m.job {
                    Job::Open => {
                        if field.is_empty() {
                            3.7
                        } else {
                            2.4
                        }
                    }
                    Job::Block => {
                        if gates_held.is_empty() {
                            2.8
                        } else {
                            2.25
                        }
                    }
                    Job::Damage => {
                        if field.is_empty() && !matches!(variant, 1 | 3) {
                            1.6
                        } else if field.len() < 3 {
                            3.1
                        } else {
                            2.3
                        }
                    }
                    Job::Heal => {
                        if field.len() < 2 {
                            0.6
                        } else if field.len() < 5 {
                            2.7
                        } else {
                            1.8
                        }
                    }
                    Job::Shield => 0.9,
                };
                let score = priority
                    - 3.4 * collision
                    - 0.65 * wait / self.gates[m.gate].first.max(1.0)
                    - 0.18 * i as f64 / planned.len() as f64;
                if best.as_ref().map_or(true, |(s, _, _)| score > *s) {
                    best = Some((score, i, wait));
                }
            }
            let Some((_, i, wait)) = best else {
                break;
            };
            let m = planned.remove(i);
            let op = &self.roster[m.deploy.operator];
            dp = (dp + wait * rate).min(self.map.max_dp) - f64::from(op.cost);
            time += wait;
            rate += 0.6 * self.kits[m.deploy.operator].income;
            if matches!(m.job, Job::Open | Job::Block) {
                gates_held.insert(m.gate);
            }
            field.push(m.deploy);
        }
        field
    }
}
