use crate::level::Geometry;
use crate::model::{Cell, Deploy, Direction, Placement};
use crate::roster::{DpUpkeep, Operator};
use crate::simulation::attack_cells;
use dtnext_data::{Package, Record};
use std::collections::{BTreeMap, BTreeSet};

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
        x ^ (x >> 31)
    }

    fn index(&mut self, len: usize) -> usize {
        (self.next() % len as u64) as usize
    }

    fn fraction(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[derive(Default)]
struct Traffic {
    ground: f64,
    air: f64,
    opening: f64,
    ground_def: f64,
    ground_res: f64,
    air_def: f64,
    air_res: f64,
    imminent: f64,
    lanes: Vec<usize>,
    air_lanes: Vec<usize>,
    civilians: Vec<(usize, f64)>,
}

struct Site {
    tile: usize,
    center: usize,
    direction: Direction,
    range: Vec<usize>,
}

struct Board {
    index: BTreeMap<Cell, usize>,
    traffic: Vec<Traffic>,
    sites: Vec<Vec<Site>>,
    range_group: Vec<usize>,
}

impl Board {
    fn new(map: &Geometry, roster: &[Operator]) -> Self {
        let mut cells = BTreeSet::new();
        cells.extend(map.tiles.iter().map(|&(cell, _)| cell));
        cells.extend(
            map.routes
                .iter()
                .flat_map(|lane| lane.cells.iter().copied()),
        );
        let index: BTreeMap<_, _> = cells.into_iter().enumerate().map(|(i, c)| (c, i)).collect();
        let mut traffic: Vec<Traffic> = (0..index.len()).map(|_| Traffic::default()).collect();
        let earliest = map
            .routes
            .iter()
            .filter(|lane| lane.count > 0)
            .map(|lane| lane.first_spawn)
            .fold(f64::INFINITY, f64::min);
        let first_exit = map
            .routes
            .iter()
            .filter(|l| !l.flying && l.count > 0)
            .map(|l| l.first_arrival)
            .fold(f64::INFINITY, f64::min);
        for (lane_id, lane) in map
            .routes
            .iter()
            .enumerate()
            .filter(|(_, lane)| lane.count > 0)
        {
            let mut seen = BTreeSet::new();
            // A loop in one route does not represent a second wave or a second blocking lane.
            for (i, cell) in lane.cells.iter().enumerate().rev() {
                if !seen.insert(cell) {
                    continue;
                }
                let progress = (i + 1) as f64 / lane.cells.len() as f64;
                let weight = (lane.count as f64).sqrt() * (0.75 + 0.5 * progress);
                let at = &mut traffic[index[cell]];
                if lane.flying {
                    at.air += weight;
                    at.air_def += weight * lane.def;
                    at.air_res += weight * lane.res;
                    at.air_lanes.push(lane_id);
                } else {
                    at.ground += weight;
                    at.ground_def += weight * lane.def;
                    at.ground_res += weight * lane.res;
                    let urgent = 1.0 / (1.0 + (lane.first_arrival - first_exit).max(0.0) / 10.0);
                    at.imminent = at.imminent.max(urgent * (0.4 + 0.6 * progress));
                    at.lanes.push(lane_id);
                }
                at.opening += weight / (1.0 + (lane.first_spawn - earliest).max(0.0) / 15.0);
            }
        }
        let peak = |f: fn(&Traffic) -> f64| traffic.iter().map(f).fold(1.0, f64::max);
        let global = peak(|v| v.air + v.ground);
        let opening = peak(|v| v.opening);
        let max_wait = map
            .fire_corridors
            .iter()
            .map(|c| c.weight)
            .fold(1.0, f64::max);
        for (&cell, &i) in &index {
            let at = &mut traffic[i];
            at.ground_def /= at.ground.max(1e-9);
            at.ground_res /= at.ground.max(1e-9);
            at.air_def /= at.air.max(1e-9);
            at.air_res /= at.air.max(1e-9);
            at.ground /= global;
            at.air /= global;
            at.opening /= opening;
            for (j, corridor) in map.fire_corridors.iter().enumerate() {
                if corridor.blockers.contains(&cell) {
                    let distance = f64::from(cell.col.abs_diff(corridor.civilian.col));
                    let proximity = 1.0 / (1.0 + 0.04 * distance);
                    at.civilians
                        .push((j, proximity * (corridor.weight / max_wait).sqrt()));
                }
            }
        }
        // The same base attack range is shared by many roster entries.
        let mut groups = BTreeMap::new();
        let mut sites = Vec::new();
        let mut range_group = Vec::with_capacity(roster.len());
        for (operator, op) in roster.iter().enumerate() {
            let group = *groups.entry(&op.range).or_insert_with(|| {
                let mut options = Vec::new();
                for (tile, &(cell, _)) in map.tiles.iter().enumerate() {
                    for direction in Direction::ALL {
                        let deploy = Deploy {
                            operator,
                            cell,
                            direction,
                        };
                        let mut range: Vec<_> = attack_cells(op, deploy)
                            .filter_map(|c| index.get(&c).copied())
                            .collect();
                        range.sort_unstable();
                        range.dedup();
                        options.push(Site {
                            tile,
                            center: index[&cell],
                            direction,
                            range,
                        });
                    }
                }
                sites.push(options);
                sites.len() - 1
            });
            range_group.push(group);
        }
        Self {
            index,
            traffic,
            sites,
            range_group,
        }
    }
}

#[derive(Default)]
struct Rating {
    damage: f64,
    opening_damage: f64,
    healing: f64,
    endurance: f64,
    income: f64,
    drain: f64,
    block: f64,
    receives_healing: bool,
    area: f64,
    arts: bool,
    hit: f64,
}

fn character<'a>(pkg: &'a Package, op: &Operator) -> Option<Record<'a>> {
    if let Some(form) = op.tmpl_id.as_deref().filter(|id| *id != op.char_id) {
        pkg.record("char_patch_table", "PatchChars", form)
    } else {
        pkg.record("character_table", "Characters", &op.char_id)
    }
}

fn unlocked<'a>(bundle: Option<Record<'a>>, op: &Operator) -> Option<Record<'a>> {
    let rows = bundle?.list("Candidates")?;
    (0..rows.len())
        .rev()
        .filter_map(|i| rows.table(i))
        .find(|row| {
            let cond = row.table("UnlockCondition");
            let phase = cond.and_then(|c| c.i64("Phase")).unwrap_or(0);
            let level = cond.and_then(|c| c.i64("Level")).unwrap_or(1);
            (i64::from(op.phase), i64::from(op.level)) >= (phase, level)
                && i64::from(op.potential_rank) >= row.i64("RequiredPotentialRank").unwrap_or(0)
        })
}

fn blackboard(row: Option<Record<'_>>) -> BTreeMap<&str, f64> {
    row.and_then(|r| r.list("Blackboard"))
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |i| list.table(i)))
        .filter_map(|pair| Some((pair.str("Key")?, f64::from(pair.f32("Value")?))))
        .collect()
}

pub fn merchant_upkeep(pkg: &Package, op: &Operator) -> Option<DpUpkeep> {
    if op.sub_profession != "merchant" {
        return None;
    }
    let trait_cost = |row| {
        let board = blackboard(row);
        let interval = *board.get("interval")?;
        let cost = -*board.get("cost")?;
        (interval.is_finite() && interval > 0.0 && cost.is_finite())
            .then(|| (cost.max(0.0) as f32, interval))
    };
    let shield_amount = |row| {
        let cost = -*blackboard(row).get("extra_cost")?;
        (cost.is_finite() && cost > 0.0).then_some(cost as f32)
    };
    let char_data = character(pkg, op);
    let lee = op.char_id == "char_322_lmlee";
    let mut shield_cost = if lee {
        let talent = char_data.and_then(|row| row.list("Talents")?.table(1));
        shield_amount(unlocked(talent, op))
    } else {
        None
    };
    let parts = op
        .module_id
        .as_deref()
        .and_then(|id| pkg.record("battle_equip_table", "Equips", id))
        .and_then(|data| data.list("Phases"))
        .and_then(|rows| {
            (0..rows.len())
                .filter_map(|i| rows.table(i))
                .find(|phase| phase.i64("EquipLevel") == Some(i64::from(op.module_level)))
        })
        .and_then(|phase| phase.list("Parts"));
    let mut upkeep = None;
    if let Some(parts) = parts {
        for part in (0..parts.len()).filter_map(|i| parts.table(i)) {
            if part.bool("IsToken") == Some(true)
                || ["ValidInGameTag", "ValidInMapTag"]
                    .iter()
                    .any(|tag| part.str(tag).is_some_and(|s| !s.is_empty()))
            {
                continue;
            }
            if upkeep.is_none() {
                upkeep = trait_cost(unlocked(part.table("OverrideTraitDataBundle"), op));
            }
            // TALENT_DATA_ONLY for Lee's second talent can change the shield's price.
            if lee && part.i64("Target") == Some(4) {
                let upgrade = unlocked(part.table("AddOrOverrideTalentDataBundle"), op)
                    .filter(|row| row.i64("TalentIndex") == Some(1));
                if let Some(cost) = shield_amount(upgrade) {
                    shield_cost = Some(cost);
                }
            }
        }
    }
    let (amount, interval) = upkeep.or_else(|| {
        trait_cost(unlocked(char_data.and_then(|row| row.table("Trait")), op))
    })?;
    Some(DpUpkeep {
        amount,
        interval,
        shield_cost,
    })
}

fn contains(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| text.contains(phrase))
}

#[derive(Default)]
struct SkillUse {
    opening: f64,
    sustained: f64,
    base_boost: f64,
    hit_boost: f64,
    healing: f64,
    regen: f64,
    defense: f64,
    health: f64,
    targets: f64,
    income: f64,
    stops_attack: bool,
    stops_block: bool,
    arts: bool,
}

// These estimates only rank proposals. Native battle determines every actual hit, cost and heal.
fn skill_use(pkg: &Package, op: &Operator, horizon: f64, first_wave: f64) -> SkillUse {
    let row = op
        .skill_id
        .as_deref()
        .and_then(|id| pkg.record("skill_table", "Skills", id))
        .and_then(|r| r.list("Levels"))
        .and_then(|levels| levels.table(usize::try_from(op.skill_level - 1).ok()?));
    let Some(row) = row else {
        return SkillUse::default();
    };
    let bb = blackboard(Some(row));
    let get = |key: &str, default: f64| bb.get(key).copied().unwrap_or(default);
    let text = row.str("Description").unwrap_or_default();
    let sp = row.table("SpData");
    let sp_field = |key: &str| sp.and_then(|r| r.i64(key)).unwrap_or(0) as f64;
    let interval = op.attack_interval.max(0.1);
    let recharge = match sp_field("SpType") as i64 {
        2 => interval * 1.3,
        4 => 2.5,
        _ => 1.0,
    } * if op.sub_profession == "duelist" {
        1.8
    } else {
        1.0
    };
    let wait = (sp_field("SpCost") - sp_field("InitSp")).max(0.0) * recharge;
    let passive = row.i64("SkillType").unwrap_or(0) == 0;
    let per_deploy = passive && contains(text, &["部署后", "部署时", "入场时"]);
    let permanent = contains(text, &["持续时间无限", "持续时间不限", "持续时间为无限"]);
    let duration = if row.i64("DurationType") == Some(1) {
        get("attack@trigger_time", 1.0).max(1.0) * interval
    } else {
        let raw = f64::from(row.f32("Duration").unwrap_or_default());
        if raw > 0.0 {
            raw
        } else if per_deploy {
            get("duration", interval)
        } else {
            interval
        }
    };
    let cycle = sp_field("SpCost") * recharge + duration;
    let uptime = |window: f64| {
        if passive {
            if per_deploy {
                (duration / window).min(1.0)
            } else {
                1.0
            }
        } else {
            let available = (window - wait).max(0.0);
            if permanent {
                available / window
            } else {
                ((available / cycle).floor() * duration + (available % cycle).min(duration))
                    / window
            }
        }
    };
    let sustained = uptime(horizon);
    let opening = uptime(first_wave);
    let attack_scale = get("attack@atk_scale", get("atk_scale", 1.0)).clamp(0.1, 6.0);
    let hits = get("attack@times", get("times", 1.0)).clamp(1.0, 8.0);
    let speed = 1.0 + get("attack_speed", 0.0) / op.attack_speed.max(1.0);
    let time_change = get("base_attack_time", 0.0);
    let faster = if time_change < 0.0 {
        interval / (interval + time_change).max(interval * 0.4)
    } else if time_change > 0.0 && text.contains("缩短") {
        1.0 / time_change.clamp(0.4, 1.0)
    } else {
        interval / (interval + time_change)
    };
    let stops_attack = contains(
        text,
        &["停止攻击", "不再攻击", "不进行攻击", "攻击变为治疗"],
    );
    let stops_block = contains(text, &["不阻挡敌人", "阻挡数变为0", "阻挡数降为0"])
        || (op.sub_profession == "bearer" && !passive);
    let primary_heal = op.heals || op.sub_profession == "guardian" && text.contains("治疗");
    let healing = if primary_heal {
        get("heal_scale", get("attack@heal_scale", 1.0))
    } else {
        0.0
    };
    let income = if text.contains("部署费用") && contains(text, &["获得", "回复", "恢复"])
    {
        let per_cast = if text.contains("总共") {
            get("value", 0.0)
        } else if text.contains("每次攻击") {
            get("cost", 0.0) * duration / interval
        } else {
            get("cost", 0.0)
        };
        per_cast.max(0.0) / cycle
    } else {
        0.0
    };
    SkillUse {
        opening,
        sustained,
        hit_boost: ((1.0 + get("atk", get("attack@atk", 0.0))) * attack_scale).clamp(0.1, 6.0),
        base_boost: ((1.0 + get("atk", get("attack@atk", 0.0)))
            * attack_scale
            * speed
            * faster
            * hits)
            .clamp(0.0, 9.0),
        healing,
        regen: sustained
            * (get("hp_recovery_per_sec", 0.0)
                + op.hp * get("hp_recovery_per_sec_by_max_hp_ratio", 0.0)),
        defense: get("def", 0.0).max(0.0),
        health: {
            let buff = get("max_hp", 0.0).max(0.0);
            if buff > 4.0 {
                buff / op.hp.max(1.0)
            } else {
                buff
            }
        },
        targets: get("attack@max_target", get("max_target", 1.0)).clamp(1.0, 5.0),
        income,
        stops_attack,
        stops_block,
        arts: contains(text, &["法术伤害", "真实伤害"]),
    }
}

fn rating(pkg: &Package, op: &Operator, horizon: f64, first_wave: f64) -> Rating {
    let char_row = character(pkg, op);
    let trait_row = unlocked(char_row.and_then(|r| r.table("Trait")), op);
    let trait_values = blackboard(trait_row);
    let get = |key: &str, default: f64| trait_values.get(key).copied().unwrap_or(default);
    let text = trait_row
        .and_then(|r| r.str("OverrideDescripton"))
        .filter(|s| !s.is_empty())
        .or_else(|| char_row.and_then(|r| r.str("Description")))
        .unwrap_or_default();
    let sub = op.sub_profession.as_str();
    let skill = skill_use(pkg, op, horizon, first_wave);
    let interval = op.attack_interval.max(0.1);
    let receives_healing = !contains(text, &["无法被友方角色治疗", "不成为其他角色的治疗目标"]);
    let area = if text.contains("阻挡的所有敌人") {
        (f64::from(op.block).clamp(1.0, 4.0) - 1.0) * 0.42
    } else if contains(text, &["群体", "所有敌人", "敌人间跳跃"]) {
        0.70
    } else {
        0.0
    };
    let mut on_hit = 1.0 + get("attack@append_atk_scale", 0.0);
    if text.contains("连续造成两次伤害") {
        on_hit *= 2.0;
    }
    if sub == "funnel" {
        on_hit += get("max_atk_scale", 1.0) * 0.65;
    }
    if sub == "lord" {
        on_hit *= (1.0 + get("atk_scale", 1.0)) / 2.0;
    }
    let inactive = if op.can_attack { 1.0 } else { 0.0 };
    let active = if skill.stops_attack || op.heals || sub == "bard" {
        0.0
    } else {
        skill.base_boost
    };
    let base = op.atk * on_hit / interval;
    let mut healing = if op.heals {
        op.atk / interval * (1.0 + skill.sustained * (skill.base_boost * skill.healing - 1.0))
    } else {
        match sub {
            "guardian" => op.atk / interval * skill.sustained * skill.healing,
            "incantationmedic" => base * get("scale", 0.5),
            "bard" => op.atk * get("attack@atk_to_hp_recovery_ratio", 0.1),
            _ => 0.0,
        }
    };
    if let Some(talents) = char_row.and_then(|r| r.list("Talents")) {
        for talent in (0..talents.len()).filter_map(|i| unlocked(talents.table(i), op)) {
            let description = talent.str("Description").unwrap_or_default();
            if description.contains("优先治疗") && description.contains("自身") {
                healing *= 0.55;
            }
        }
    }
    if contains(text, &["恢复三个", "友方单位间跳跃", "所有友军"]) {
        healing *= 1.65;
    }
    let mut regen = skill.regen;
    if !receives_healing && contains(text, &["每次攻击", "每攻击到"]) {
        regen += get("value", 0.0) * (1.0 + area) / interval;
    }
    if let Some(talents) = char_row.and_then(|r| r.list("Talents")) {
        for t in (0..talents.len()).filter_map(|i| unlocked(talents.table(i), op)) {
            let detail = t.str("Description").unwrap_or_default();
            if !contains(detail, &["每秒回复", "每秒恢复"]) {
                continue;
            }
            let values = blackboard(Some(t));
            let amount = values
                .get("hp_recovery_per_sec_by_max_hp_ratio")
                .copied()
                .unwrap_or_default()
                * op.hp
                + values
                    .get("hp_recovery_per_sec")
                    .copied()
                    .unwrap_or_default();
            if !contains(detail, &["友方", "友军", "干员", "目标"]) {
                let uptime = if detail.contains("技能未开启") {
                    1.0 - skill.sustained
                } else if detail.contains("技能开启") {
                    skill.sustained
                } else {
                    1.0
                };
                regen += amount * uptime;
            }
        }
    }
    let defense = op.def
        * (1.0 + skill.defense * skill.sustained)
        * (1.0
            + if sub == "phalanx" {
                get("def", 0.0) * (1.0 - skill.sustained)
            } else {
                0.0
            });
    let health = op.hp * (1.0 + skill.health * skill.sustained);
    let endurance = ((health + 8.0 * regen.max(0.0))
        * (1.0 + defense.max(0.0) / 400.0)
        * (1.0 + op.res.max(0.0) / 100.0))
        .sqrt();
    let drain = if sub == "merchant" {
        merchant_upkeep(pkg, op).map_or(0.0, DpUpkeep::rate)
    } else {
        (-get("cost", 0.0)).max(0.0) / get("interval", 1.0).max(0.1)
    };
    let block = f64::from(op.block)
        * (1.0
            - if skill.stops_block {
                skill.sustained
            } else {
                0.0
            });
    Rating {
        damage: base * (inactive + skill.sustained * (active - inactive)),
        opening_damage: base * (inactive + skill.opening * (active - inactive)),
        healing,
        endurance,
        income: skill.income,
        drain,
        block,
        receives_healing,
        area: area + 0.34 * (skill.targets - 1.0).max(0.0) * skill.sustained,
        arts: op.arts || skill.arts && skill.sustained > 0.5,
        hit: op.atk * (1.0 + skill.sustained * (skill.hit_boost - 1.0)),
    }
}

fn ratings(pkg: &Package, roster: &[Operator], map: &Geometry) -> Vec<Rating> {
    let first = map
        .routes
        .iter()
        .filter(|lane| !lane.flying && lane.count > 0)
        .map(|lane| lane.first_arrival)
        .fold(f64::INFINITY, f64::min);
    let last = map
        .routes
        .iter()
        .map(|lane| lane.first_arrival)
        .fold(0.0, f64::max);
    let horizon = (last + (map.expected as f64).sqrt() * 4.0).max(60.0);
    let mut result: Vec<_> = roster
        .iter()
        .map(|op| rating(pkg, op, horizon, first.clamp(10.0, horizon)))
        .collect();
    let scale = |mut values: Vec<f64>| {
        values.sort_by(f64::total_cmp);
        values
            .get(values.len() * 4 / 5)
            .copied()
            .unwrap_or(1.0)
            .max(1.0)
    };
    let dps = scale(
        result
            .iter()
            .filter(|r| r.damage > 0.0)
            .map(|r| r.damage)
            .collect(),
    );
    let hps = scale(
        roster
            .iter()
            .zip(&result)
            .filter(|(op, _)| op.heals)
            .map(|(_, r)| r.healing)
            .collect(),
    );
    let bulk = scale(result.iter().map(|r| r.endurance).collect());
    for r in &mut result {
        r.damage = (r.damage / dps).max(0.0).powf(0.80);
        r.opening_damage = (r.opening_damage / dps).max(0.0).powf(0.80);
        r.healing = (r.healing / hps).max(0.0).powf(0.80);
        r.endurance /= bulk;
    }
    result
}

#[derive(Default)]
struct Demand {
    ground: f64,
    air: f64,
    guard: f64,
    heal: f64,
    shelter: f64,
    support: f64,
    imminent: f64,
}

#[derive(Default)]
struct View {
    patients: f64,
    ground: f64,
    air: f64,
    ground_def: f64,
    ground_res: f64,
    air_def: f64,
    air_res: f64,
}

impl View {
    fn from(site: &Site, demand: &[Demand], traffic: &[Traffic]) -> Self {
        let mut view = Self::default();
        for &i in &site.range {
            let at = &demand[i];
            let defense = &traffic[i];
            view.patients += at.heal;
            view.ground += at.ground;
            view.air += at.air;
            view.ground_def += at.ground * defense.ground_def;
            view.ground_res += at.ground * defense.ground_res;
            view.air_def += at.air * defense.air_def;
            view.air_res += at.air * defense.air_res;
        }
        view.ground_def /= view.ground.max(1e-9);
        view.ground_res /= view.ground.max(1e-9);
        view.air_def /= view.air.max(1e-9);
        view.air_res /= view.air.max(1e-9);
        view.patients = view.patients.ln_1p();
        view
    }

    fn fire(&self, rating: &Rating, air: bool) -> f64 {
        let effectiveness = |def: f64, res: f64| {
            if rating.arts {
                (1.0 - res / 100.0).clamp(0.05, 1.5)
            } else {
                (1.0 - def / rating.hit.max(1.0)).clamp(0.05, 1.0)
            }
        };
        (self.ground * effectiveness(self.ground_def, self.ground_res)
            + if air {
                2.0 * self.air * effectiveness(self.air_def, self.air_res)
            } else {
                0.0
            })
        .ln_1p()
    }
}

fn role(op: &Operator) -> usize {
    if op.heals || op.sub_profession == "bard" {
        0
    } else if op.placement != Placement::Ranged && op.block > 0 {
        1
    } else {
        2
    }
}

pub struct ProposalPool<'a> {
    map: &'a Geometry,
    roster: &'a [Operator],
    board: Board,
    rating: Vec<Rating>,
}

struct Formation<'a> {
    map: &'a Geometry,
    roster: &'a [Operator],
    board: &'a Board,
    rating: &'a [Rating],
    targets: [f64; 3],
    escort: f64,
    variety: f64,
}

impl<'a> Formation<'a> {
    fn new(pool: &'a ProposalPool, cap: usize, rng: &mut Random) -> Self {
        let map = pool.map;
        let air = map
            .routes
            .iter()
            .filter(|lane| lane.flying)
            .map(|lane| lane.count)
            .sum::<usize>() as f64;
        let total = map
            .routes
            .iter()
            .map(|lane| lane.count)
            .sum::<usize>()
            .max(1) as f64;
        let civilian = !map.civilians.is_empty();
        let medics = if cap < 3 {
            0.2
        } else {
            cap as f64 * (if civilian { 0.25 } else { 0.17 }) * (0.82 + 0.45 * rng.fraction())
        };
        let frontline = (cap as f64 - medics) * (0.47 + 0.23 * rng.fraction() - 0.36 * air / total);
        let targets = [medics, frontline, cap as f64 - medics - frontline];
        Self {
            map,
            roster: pool.roster,
            board: &pool.board,
            rating: &pool.rating,
            targets,
            escort: if civilian {
                0.65 + 1.05 * rng.fraction()
            } else {
                0.0
            },
            variety: 0.14 + 0.36 * rng.fraction(),
        }
    }

    fn demand(&self, team: &[Deploy], opening: f64) -> Vec<Demand> {
        let mut demand: Vec<Demand> = (0..self.board.traffic.len())
            .map(|_| Demand::default())
            .collect();
        let mut lane_blocks = vec![0.0; self.map.routes.len()];
        let mut lane_fire = vec![0.0; self.map.routes.len()];
        let mut civil_guards = vec![0.0; self.map.fire_corridors.len()];
        for &deploy in team {
            let op = &self.roster[deploy.operator];
            let rating = &self.rating[deploy.operator];
            let pos = self.board.index[&deploy.cell];
            let traffic = &self.board.traffic[pos];
            if rating.receives_healing {
                demand[pos].heal += 0.85 + traffic.ground + if role(op) == 1 { 0.5 } else { 0.0 };
            }
            if role(op) == 1 {
                for &lane in &traffic.lanes {
                    lane_blocks[lane] += rating.block.min(2.0) / 2.0;
                }
            }
            for &(civil, protection) in &traffic.civilians {
                civil_guards[civil] += protection.powi(3) * rating.endurance;
            }
            for cell in attack_cells(op, deploy) {
                let Some(&i) = self.board.index.get(&cell) else {
                    continue;
                };
                let at = &mut demand[i];
                at.support += rating.healing;
                if rating.damage > 0.0 {
                    at.ground += rating.damage;
                    for &lane in &self.board.traffic[i].lanes {
                        lane_fire[lane] += rating.damage;
                    }
                    if op.hits_air {
                        at.air += rating.damage;
                        for &lane in &self.board.traffic[i].air_lanes {
                            lane_fire[lane] += rating.damage;
                        }
                    }
                }
            }
        }
        for (at, traffic) in demand.iter_mut().zip(&self.board.traffic) {
            let urgent = 1.0 + opening * traffic.opening;
            let uncovered = |lanes: &[usize]| {
                lanes
                    .iter()
                    .map(|&id| 1.0 / (1.0 + 0.22 * lane_fire[id]))
                    .fold(0.0, f64::max)
            };
            at.ground = urgent * traffic.ground * (0.65 + 0.7 * uncovered(&traffic.lanes))
                / (1.0 + 0.48 * at.ground);
            at.air = urgent * traffic.air * (0.65 + 0.7 * uncovered(&traffic.air_lanes))
                / (1.0 + 0.75 * at.air);
            let overlap = traffic.lanes.iter().map(|&id| lane_blocks[id]).sum::<f64>()
                / traffic.lanes.len().max(1) as f64;
            at.guard = urgent * traffic.ground / (1.0 + 0.95 * overlap);
            at.imminent = traffic.imminent / (1.0 + 1.8 * overlap);
            at.shelter = traffic
                .civilians
                .iter()
                .map(|&(i, coverage)| coverage.powi(2) / (1.0 + civil_guards[i]))
                .fold(0.0, f64::max);
            at.heal =
                (at.heal + 0.28 * at.guard + 0.22 * self.escort * at.shelter) / (1.0 + at.support);
        }
        demand
    }

    fn choose(
        &self,
        team: &[Deploy],
        slot: usize,
        rng: &mut Random,
        keep_operator: Option<usize>,
        keep_cell: Option<Cell>,
        previous: Option<Deploy>,
    ) -> Option<Deploy> {
        let mut counts = [0usize; 3];
        let mut used = vec![false; self.roster.len()];
        let mut used_ids = BTreeSet::new();
        let mut occupied = vec![false; self.board.traffic.len()];
        let mut income = if self.map.dp_interval > 0.0 {
            1.0 / self.map.dp_interval
        } else {
            0.0
        };
        for d in team {
            let rating = &self.rating[d.operator];
            counts[role(&self.roster[d.operator])] += 1;
            income += rating.income - rating.drain;
            occupied[self.board.index[&d.cell]] = true;
            used[d.operator] = true;
            used_ids.insert(self.roster[d.operator].char_id.as_str());
        }
        let opening = 1.0 / (1.0 + slot as f64 * 0.65);
        let demand = self.demand(team, opening);
        let immediate_ground = slot == 0 && demand.iter().any(|d| d.imminent > 0.0);
        let mut views: Vec<Vec<Option<View>>> =
            (0..self.board.sites.len()).map(|_| Vec::new()).collect();
        let mut best = None;
        let mut highest = f64::NEG_INFINITY;
        for (id, op) in self.roster.iter().enumerate() {
            if used[id]
                || used_ids.contains(op.char_id.as_str())
                || keep_operator.is_some_and(|k| k != id)
                || self.map.excluded.contains(&op.char_id)
                || f64::from(op.cost) > self.map.max_dp
                || previous.is_some_and(|old| keep_operator.is_none() && old.operator == id)
            {
                continue;
            }
            let rating = &self.rating[id];
            let class = role(op);
            let need = ((self.targets[class] + 0.6) / (counts[class] as f64 + 0.7)).sqrt();
            let delay = (f64::from(op.cost) - self.map.initial_dp).max(0.0) / income.max(0.1);
            let cost = 1.0
                + opening * (0.017 * f64::from(op.cost) + 0.068 * delay)
                + 2.8 * rating.drain / income.max(0.25);
            let mut priority = need * (1.0 + self.variety * 1.7 * rng.fraction()) / cost;
            // The generated formation holds its positions. Brief on-deploy bursts and
            // player-placed tokens cannot substitute for sustained damage in these slots.
            priority *= match op.sub_profession.as_str() {
                "executor" => 0.36,
                "summoner" => 0.45,
                "traper" => 0.72,
                _ => 1.0,
            };
            if slot < 3 && class == 1 {
                priority *=
                    (0.70 + 0.20 * rating.block.min(3.0)) * (1.0 + 0.75 * rating.income.min(1.0));
            }
            if class == 0 && counts[1] + counts[2] == 0 {
                priority *= 0.16;
            }
            if immediate_ground && (class != 1 || rating.block < 0.8) {
                priority *= 0.38;
            }
            let group = self.board.range_group[id];
            let sites = &self.board.sites[group];
            let range_views = &mut views[group];
            range_views.resize_with(sites.len(), || None);
            let output = (1.0 - opening) * rating.damage + opening * rating.opening_damage;
            for (site, cached_view) in sites.iter().zip(range_views.iter_mut()) {
                let (cell, kind) = self.map.tiles[site.tile];
                if !kind.accepts(op.placement)
                    || occupied[site.center]
                    || keep_cell.is_some_and(|c| c != cell)
                    || previous.is_some_and(|old| keep_operator.is_some() && old.cell == cell)
                {
                    continue;
                }
                let view = cached_view
                    .get_or_insert_with(|| View::from(site, &demand, &self.board.traffic));
                let center = &demand[site.center];
                let fire = view.fire(rating, op.hits_air);
                let attack = output * (0.12 + fire) * (1.0 + rating.area * (fire / (fire + 0.8)));
                let care = rating.healing * (0.1 + view.patients);
                let block = if class == 1 {
                    rating.block.sqrt() * center.guard
                } else {
                    0.0
                };
                let protect = center.shelter * self.escort * (1.0 - 0.8 * opening);
                let support = if rating.receives_healing {
                    center.support.min(2.0)
                } else {
                    0.0
                };
                let hold = rating.endurance * (block + protect) * (1.0 + 0.22 * support);
                let front = if class == 1 {
                    center.imminent * rating.block.min(2.0) * (0.4 + output) * opening * 1.55
                } else {
                    0.0
                };
                let value = attack + care + hold + front + opening * rating.income * 2.1;
                let score = (value + 0.02) * priority * (1.0 + self.variety * rng.fraction());
                if score > highest {
                    highest = score;
                    best = Some(Deploy {
                        operator: id,
                        cell,
                        direction: site.direction,
                    });
                }
            }
        }
        best
    }
}

impl<'a> ProposalPool<'a> {
    pub fn new(pkg: &Package, map: &'a Geometry, roster: &'a [Operator]) -> Self {
        Self {
            map,
            roster,
            board: Board::new(map, roster),
            rating: ratings(pkg, roster, map),
        }
    }

    pub fn propose(
        &self,
        parent: Option<&[Deploy]>,
        iteration: usize,
        max_squad: usize,
        seed: u64,
    ) -> Vec<Deploy> {
        let map = self.map;
        let roster = self.roster;
        let cap = max_squad
            .min(map.deploy_limit)
            .min(map.tiles.len())
            .min(roster.len());
        if cap == 0 {
            return Vec::new();
        }
        let mut rng = Random(seed ^ (iteration as u64).wrapping_mul(0xd1342543de82ef95));
        let mut team = Vec::new();
        for &d in parent.into_iter().flatten() {
            if team.len() == cap {
                break;
            }
            if roster.get(d.operator).is_some_and(|op| {
                !map.excluded.contains(&op.char_id)
                    && f64::from(op.cost) <= map.max_dp
                    && map
                        .tiles
                        .iter()
                        .any(|&(cell, kind)| cell == d.cell && kind.accepts(op.placement))
            }) && !team.iter().any(|other: &Deploy| {
                roster[other.operator].char_id == roster[d.operator].char_id || other.cell == d.cell
            }) {
                team.push(d);
            }
        }
        let mode = rng.index(8);
        if team.len() == cap && team.len() > 1 && mode < 2 {
            let from = rng.index(team.len());
            let to = (from + 1 + rng.index(team.len() - 1)) % team.len();
            let unit = team.remove(from);
            team.insert(to, unit);
            return team;
        }
        if !team.is_empty() && mode == 2 && team.len() == cap {
            let i = rng.index(team.len());
            let dir = Direction::ALL
                .iter()
                .position(|&dir| dir == team[i].direction)
                .unwrap();
            team[i].direction = Direction::ALL[(dir + 1 + rng.index(3)) % 4];
            return team;
        }
        let formation = Formation::new(self, cap, &mut rng);
        if !team.is_empty() {
            let edits = if mode == 7 && team.len() > 2 { 2 } else { 1 };
            for _ in 0..edits {
                let index = rng.index(team.len());
                let old = team.remove(index);
                let retain_op = (mode == 3 || mode == 4).then_some(old.operator);
                let retain_cell = (mode == 5).then_some(old.cell);
                let next = formation
                    .choose(&team, index, &mut rng, retain_op, retain_cell, Some(old))
                    .or_else(|| {
                        formation.choose(
                            &team,
                            index,
                            &mut rng,
                            Some(old.operator),
                            None,
                            Some(old),
                        )
                    })
                    .unwrap_or_else(|| {
                        let mut changed = old;
                        changed.direction = *Direction::ALL
                            .iter()
                            .find(|&&dir| dir != old.direction)
                            .unwrap();
                        changed
                    });
                team.insert(index, next);
            }
        }
        while team.len() < cap {
            let Some(next) = formation.choose(&team, team.len(), &mut rng, None, None, None) else {
                break;
            };
            team.push(next);
        }
        team
    }
}
