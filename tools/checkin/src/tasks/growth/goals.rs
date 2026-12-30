use super::*;
use anyhow::{bail, ensure};
use serde::Serialize;
use std::cmp::Reverse;

#[derive(Default)]
pub(super) struct Training {
    pub slot: String,
    pub level: i64,
    pub trainer: i64,
    pub inst: i64,
    pub state: i64,
    pub index: Option<usize>,
}

impl Training {
    pub fn read(data: &Value) -> Self {
        let building = &data["building"];
        let level = |slot: &str| num(&building["roomSlots"][slot]["level"]);
        let Some((slot, room)) = entries(&building["rooms"]["TRAINING"])
            .min_by_key(|(slot, _)| (Reverse(level(slot)), *slot))
        else {
            return Self::default();
        };
        let trainee = &room["trainee"];
        let inst = num(&trainee["charInstId"]);
        Self {
            slot: slot.into(),
            level: level(slot),
            trainer: num(&room["trainer"]["charInstId"]),
            inst,
            state: if inst > 0 { num(&trainee["state"]) } else { 0 },
            index: trainee["targetSkill"].as_u64().map(|n| n as usize),
        }
    }
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Progress {
    pub elite: usize,
    pub level: usize,
    pub skill_level: usize,
    pub masteries: Vec<usize>,
}

impl Progress {
    pub fn label(&self) -> String {
        let levels = self
            .masteries
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join("/");
        let mastery = if levels.is_empty() {
            String::new()
        } else {
            format!(" 专精{levels}")
        };
        format!(
            "精英{} Lv{} 技能{}{}",
            self.elite, self.level, self.skill_level, mastery
        )
    }
}

pub(super) struct Operator {
    pub inst: i64,
    pub name: String,
    pub current: Progress,
    pub unlocked: Vec<bool>,
    row: &'static Value,
    exp: i64,
    rarity: usize,
}

fn phase(cond: &Value) -> usize {
    let value = &cond["unlockCond"]["phase"];
    value
        .as_u64()
        .or_else(|| value.as_str()?.strip_prefix("PHASE_")?.parse().ok())
        .unwrap_or(0) as usize
}

fn rank(owned: &Value) -> (i64, i64, i64) {
    (
        num(&owned["evolvePhase"]),
        num(&owned["level"]),
        num(&owned["mainSkillLvl"]),
    )
}

fn skill_state<'a>(owned: &'a Value, skill: &Value, index: usize) -> &'a Value {
    let skills = list(&owned["skills"]);
    skills
        .iter()
        .find(|s| skill["skillId"].is_string() && s["skillId"] == skill["skillId"])
        .or_else(|| skills.get(index))
        .unwrap_or(&Value::Null)
}

impl Operator {
    fn read(catalog: &Catalog, id: &str, owned: &Value) -> Result<Self> {
        let row = &catalog.chars[id];
        ensure!(
            !list(&row["phases"]).is_empty(),
            "干员表没有 {id} 的培养数据"
        );
        let rarity = row["rarity"]
            .as_str()
            .and_then(|tier| tier.strip_prefix("TIER_"))
            .and_then(|tier| tier.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1))
            .context("干员稀有度缺失")?;
        let (elite, level, main) = rank(owned);
        let mut masteries = Vec::new();
        let mut unlocked = Vec::new();
        for (index, skill) in list(&row["skills"]).iter().enumerate() {
            let state = skill_state(owned, skill, index);
            masteries.push(num(&state["specializeLevel"]).clamp(0, 3) as usize);
            let flag = &state["unlock"];
            unlocked.push(flag == true || flag == 1 || (flag.is_null() && index == 0));
        }
        Ok(Self {
            row,
            rarity,
            unlocked,
            current: Progress {
                elite: elite.clamp(0, 2) as usize,
                level: level.max(1) as usize,
                skill_level: main.clamp(1, 7) as usize,
                masteries,
            },
            inst: num(&owned["instId"]),
            exp: num(&owned["exp"]).max(0),
            name: row["name"].as_str().unwrap_or(id).into(),
        })
    }

    pub fn cap(&self, levels: &Value, elite: usize) -> Result<usize> {
        self.row["phases"][elite]["maxLevel"]
            .as_u64()
            .filter(|n| *n > 0)
            .or_else(|| {
                levels["maxLevel"][self.rarity][elite]
                    .as_u64()
                    .filter(|n| *n > 0)
            })
            .map(|n| n as usize)
            .context("缺少等级上限")
    }

    fn target(&self, levels: &Value, raw: &Value, notes: &mut Vec<String>) -> Result<Progress> {
        let mut target = self.current.clone();
        let mut clamp = |key: &str, raw: &Value, min: usize, max: usize| {
            let Some(request) = raw.as_i64() else {
                return min;
            };
            let bounded = request.clamp(min as i64, max.max(min) as i64);
            if request != bounded {
                notes.push(format!(
                    "{}的{key}目标 {request} 超出范围，按 {bounded} 处理",
                    self.name
                ));
            }
            bounded as usize
        };
        target.elite = clamp(
            "精英阶段",
            &raw["elite"],
            target.elite,
            list(&self.row["phases"]).len() - 1,
        );
        let min = if target.elite > self.current.elite {
            1
        } else {
            target.level
        };
        target.level = clamp("等级", &raw["level"], min, self.cap(levels, target.elite)?);
        target.skill_level = clamp("技能等级", &raw["skillLevel"], target.skill_level, 7);
        let mastery = &raw["mastery"];
        for (i, level) in target.masteries.iter_mut().enumerate() {
            let value = if mastery.is_array() {
                &mastery[i]
            } else {
                mastery
            };
            *level = clamp("专精", value, *level, 3);
        }
        if ["elite", "level", "skillLevel", "mastery"]
            .iter()
            .all(|field| raw[*field].is_null())
        {
            notes.push(format!("{}没有指定任何培养项", self.name));
        }
        Ok(target)
    }

    fn achieved(&self, owned: &Value, raw: &Value, target: &Progress) -> bool {
        // 规划时可以按初始练度估算。清理目标必须有真实进度，已扣材料的在训专精仍算未完成。
        if self.inst <= 0
            || self.current != *target
            || owned["evolvePhase"].as_u64() != Some(self.current.elite as u64)
            || owned["level"].as_u64() != Some(self.current.level as u64)
        {
            return false;
        }
        let mut specified = false;
        for (key, range) in [("elite", 0..=2), ("level", 1..=90), ("skillLevel", 1..=7)] {
            let Some(value) = raw.get(key) else { continue };
            if !value.as_i64().is_some_and(|n| range.contains(&n)) {
                return false;
            }
            if key == "skillLevel"
                && owned["mainSkillLvl"].as_u64() != Some(self.current.skill_level as u64)
            {
                return false;
            }
            specified = true;
        }
        let Some(mastery) = raw.get("mastery") else {
            return specified;
        };
        let count = self.current.masteries.len();
        let targets = mastery.as_array().map_or(count, Vec::len);
        targets > 0
            && targets <= count
            && (0..targets).all(|index| {
                let requested = if mastery.is_array() {
                    &mastery[index]
                } else {
                    mastery
                };
                let skill = &self.row["skills"][index];
                let actual = skill_state(owned, skill, index);
                requested.as_u64().is_some_and(|n| n <= 3)
                    && actual["specializeLevel"].as_u64()
                        == Some(self.current.masteries[index] as u64)
                    && (actual["skillId"].is_null() || actual["skillId"] == skill["skillId"])
            })
    }

    fn milestones(
        &self,
        levels: &Value,
        target: &Progress,
        notes: &mut Vec<String>,
    ) -> Result<Vec<Milestone>> {
        let mut result = Vec::new();
        let current = &self.current;
        for elite in current.elite..=target.elite {
            let from = if elite == current.elite {
                current.level
            } else {
                1
            };
            let to = if elite == target.elite {
                target.level
            } else {
                self.cap(levels, elite)?
            };
            if from < to {
                let paid = if elite == current.elite { self.exp } else { 0 };
                let (exp, gold) = level_cost(levels, elite, from, to, paid)?;
                let mut costs = Items::new();
                add(&mut costs, GOLD, gold);
                result.push(Milestone {
                    change: Change::Level { elite, to, exp },
                    costs,
                });
            }
            if elite < target.elite {
                let gold = levels["evolveGoldCost"][self.rarity][elite]
                    .as_i64()
                    .filter(|v| *v >= 0)
                    .context("缺少精英化费用")?;
                let mut costs = materials(&self.row["phases"][elite + 1]["evolveCost"], "id");
                add(&mut costs, GOLD, gold);
                result.push(Milestone {
                    change: Change::Evolve(elite + 1),
                    costs,
                });
            }
        }
        if target.skill_level > current.skill_level {
            let mut costs = Items::new();
            let mut required = 0;
            for level in current.skill_level..target.skill_level {
                let entry = &self.row["allSkillLvlup"][level - 1];
                ensure!(
                    entry["lvlUpCost"].is_array(),
                    "缺少技能等级 {} 的费用",
                    level + 1
                );
                required = required.max(phase(entry));
                merge(&mut costs, &materials(&entry["lvlUpCost"], "id"));
            }
            if required > target.elite {
                notes.push(format!(
                    "{}技能升到 {} 需要精英{required}",
                    self.name, target.skill_level
                ));
            }
            result.push(Milestone {
                change: Change::Skill {
                    to: target.skill_level,
                    required,
                },
                costs,
            });
        }
        for (index, &end) in target.masteries.iter().enumerate() {
            let skill = &self.row["skills"][index];
            for mastery in current.masteries[index]..end {
                let cond = &skill["levelUpCostCond"][mastery];
                ensure!(
                    cond["levelUpCost"].is_array(),
                    "缺少技能{}专精{}的费用",
                    index + 1,
                    mastery + 1
                );
                let required = phase(cond).max(phase(skill));
                if required > target.elite || target.skill_level < 7 {
                    notes.push(format!(
                        "{}技能{}专精需要精英{required}且技能达到 7 级",
                        self.name,
                        index + 1
                    ));
                }
                result.push(Milestone {
                    change: Change::Mastery {
                        index,
                        to: mastery + 1,
                        required,
                    },
                    costs: materials(&cond["levelUpCost"], "id"),
                });
            }
        }
        Ok(result)
    }
}

pub(super) fn level_edge(levels: &Value, phase: usize, level: usize) -> Result<(i64, i64)> {
    let exp = levels["characterExpMap"][phase][level - 1]
        .as_i64()
        .filter(|v| *v > 0);
    let gold = levels["characterUpgradeCostMap"][phase][level - 1]
        .as_i64()
        .filter(|v| *v >= 0);
    exp.zip(gold)
        .with_context(|| format!("升级表缺少精英{phase} Lv{level} 的费用"))
}

fn level_cost(
    levels: &Value,
    phase: usize,
    from: usize,
    to: usize,
    paid: i64,
) -> Result<(i64, i64)> {
    let mut exp = 0;
    let mut gold = 0;
    for level in from..to {
        let (need, price) = level_edge(levels, phase, level)?;
        exp += need;
        gold += price;
        if level == from {
            exp -= paid;
            gold -= ((price as f32 / need as f32) * paid as f32).round() as i64;
        }
    }
    ensure!(exp > 0 && gold >= 0, "当前经验与等级表不符");
    Ok((exp, gold))
}

#[derive(Clone, Copy)]
pub(super) enum Change {
    Level {
        elite: usize,
        to: usize,
        exp: i64,
    },
    Evolve(usize),
    Skill {
        to: usize,
        required: usize,
    },
    Mastery {
        index: usize,
        to: usize,
        required: usize,
    },
}

pub(super) struct Milestone {
    pub change: Change,
    pub costs: Items,
}

pub(super) struct Goal {
    pub index: Option<usize>,
    pub done: bool,
    pub raw: Value,
    pub operator: Operator,
    pub target: Progress,
    pub steps: Vec<Milestone>,
}

pub(super) struct Goals {
    pub goals: Vec<Goal>,
    pub notes: Vec<String>,
    pub room: Training,
    pub finished: Option<(i64, String, usize, usize)>,
    pub busy: Option<String>,
}

impl Goals {
    pub fn resolve(ctx: &Context, catalog: &Catalog) -> Self {
        let config = &ctx.config["battlePlan"]["growth"];
        let troop = &ctx.data["troop"];
        let mut room = Training::read(&ctx.data);
        let mut owned = BTreeMap::<&str, &Value>::new();
        let mut trainee = None;
        let mut busy = None;
        let now = ctx.now();
        for (_, row) in entries(&troop["chars"]) {
            let Some(id) = row["charId"].as_str() else {
                continue;
            };
            if owned.get(id).map_or(true, |other| rank(row) > rank(other)) {
                owned.insert(id, row);
            }
            let inst = num(&row["instId"]);
            let in_room = inst > 0 && inst == room.inst;
            if in_room {
                trainee = Some(row);
            }
            for (index, skill) in list(&row["skills"]).iter().enumerate() {
                let end = num(&skill["completeUpgradeTime"]);
                if skill["state"] != 1 || end <= 0 {
                    continue;
                }
                if in_room && room.index.is_none() {
                    room.index = Some(index);
                }
                if in_room && (end <= now || room.state == 2) {
                    room.state = 2;
                } else if end > now {
                    busy = Some(format!(
                        "技能{}正在专精，约剩 {} 小时",
                        index + 1,
                        (end - now + 3599) / 3600
                    ));
                } else {
                    busy = Some("已完成的专精与训练室学员不匹配，未领取".into());
                }
            }
        }
        let mut notes = Vec::new();
        let mut configured: Vec<_> = list(&config["goals"])
            .iter()
            .enumerate()
            .map(|(index, raw)| (Some(index), raw.clone()))
            .collect();
        if config["autoTraining"]["enabled"] == true {
            match auto_goal(ctx, catalog, &owned, &room, trainee) {
                Ok((goal, note)) => {
                    if !configured.iter().any(|(_, g)| char_id(g) == char_id(&goal)) {
                        configured.insert(0, (None, goal));
                        notes.push(note);
                    }
                }
                Err(error) => notes.push(format!("自动训练跳过，{error}")),
            }
        }
        let mut finished = None;
        if room.state == 1 {
            busy.get_or_insert_with(|| "训练室已有专精进行中".into());
        } else if room.state == 2 {
            if config["execute"]["mastery"] != false {
                if let (Some(row), Some(index)) = (trainee, room.index) {
                    if let Ok(op) = Operator::read(catalog, char_id(row), row) {
                        if let Some(&current) = op.current.masteries.get(index).filter(|&&m| m < 3)
                        {
                            finished = Some((op.inst, op.name, index, current + 1));
                        }
                    }
                }
            }
            if finished.is_none() {
                busy = Some("训练室有待领取的专精，专精执行关闭或学员数据无法对应".into());
            }
        }
        let mut goals = Vec::new();
        for (index, raw) in configured {
            let id = char_id(&raw);
            let mut resolve = || -> Result<_> {
                ensure!(!id.is_empty(), "养成目标缺少 charId");
                ensure!(catalog.chars[id].is_object(), "干员表没有该干员");
                let row = owned.get(id).copied().unwrap_or(&Value::Null);
                let op = Operator::read(catalog, id, row)?;
                if op.inst <= 0 {
                    notes.push(format!("尚未拥有{}，只按初始进度估算材料", op.name));
                }
                let target = op.target(catalog.leveling, &raw, &mut notes)?;
                let mut steps = op.milestones(catalog.leveling, &target, &mut notes)?;
                // 已开训的一级已扣过材料，待领取时也不能再次计入需求。
                if op.inst == room.inst && matches!(room.state, 1 | 2) {
                    steps.retain(|step| {
                        !matches!(step.change, Change::Mastery { index, to, .. }
                        if room.index == Some(index) && op.current.masteries[index] + 1 == to)
                    });
                }
                let done = op.achieved(row, &raw, &target);
                Ok((op, target, steps, done))
            };
            match resolve() {
                Ok((operator, target, steps, done)) => goals.push(Goal {
                    index,
                    done,
                    raw,
                    operator,
                    target,
                    steps,
                }),
                Err(error) => {
                    let label =
                        index.map_or_else(|| "自动训练".to_owned(), |n| format!("第 {} 项", n + 1));
                    notes.push(format!("忽略{label}养成目标，{error}"));
                }
            }
        }
        Self {
            goals,
            notes,
            room,
            finished,
            busy,
        }
    }
}

fn char_id(value: &Value) -> &str {
    value["charId"].as_str().unwrap_or_default().trim()
}

fn auto_goal(
    ctx: &Context,
    catalog: &Catalog,
    owned: &BTreeMap<&str, &Value>,
    room: &Training,
    trainee: Option<&Value>,
) -> Result<(Value, String)> {
    let config = &ctx.config["battlePlan"]["growth"];
    ensure!(config["execute"]["mastery"] != false, "已关闭专精执行");
    let prefer = config["autoTraining"]["preferSquadSkills"] != false;
    let squad: Vec<_> = entries(&ctx.data["troop"]["squads"])
        .flat_map(|(_, squad)| list(&squad["slots"]))
        .filter_map(|slot| {
            Some((
                slot["charInstId"].as_i64()?,
                slot["skillIndex"].as_u64()? as usize,
            ))
        })
        .collect();
    let selected = |op: &Operator, id: &str, index: usize| {
        let mut levels = op.current.masteries.clone();
        levels[index] = 3;
        let note = format!("自动训练选择{}的技能{}，目标专精三", op.name, index + 1);
        (json!({"charId": id, "mastery": levels}), note)
    };
    if room.inst > 0 {
        let row = trainee.context("训练位学员不在干员列表中")?;
        let id = char_id(row);
        let op = Operator::read(catalog, id, row)?;
        let levels = &op.current.masteries;
        let index = room
            .index
            .filter(|&i| i < levels.len())
            .or_else(|| {
                squad
                    .iter()
                    .find(|&&(inst, i)| {
                        prefer && inst == op.inst && levels.get(i).is_some_and(|m| *m < 3)
                    })
                    .map(|s| s.1)
            })
            .or_else(|| {
                (0..levels.len())
                    .filter(|&i| levels[i] < 3)
                    .min_by_key(|&i| Reverse(levels[i]))
            })
            .context("训练位学员没有可继续专精的技能")?;
        ensure!(levels[index] < 3, "训练位技能已经专精三");
        return Ok(selected(&op, id, index));
    }
    let stock = inventory(&ctx.data);
    let mut best = None;
    for (&id, &row) in owned {
        let Ok(op) = Operator::read(catalog, id, row) else {
            continue;
        };
        if op.current.skill_level < 7 || op.inst <= 0 {
            continue;
        }
        for (index, &level) in op.current.masteries.iter().enumerate() {
            if level >= 3 || !op.unlocked[index] {
                continue;
            }
            let cond = &op.row["skills"][index]["levelUpCostCond"][level];
            if !cond["levelUpCost"].is_array() || op.current.elite < phase(cond) {
                continue;
            }
            let costs = materials(&cond["levelUpCost"], "id");
            if costs
                .iter()
                .any(|(item, &cost)| quantity(&stock, item) < cost)
            {
                continue;
            }
            let used = prefer && squad.contains(&(op.inst, index));
            let score = (
                used,
                op.rarity,
                level,
                op.current.level,
                Reverse(id),
                Reverse(index),
            );
            if best.as_ref().map_or(true, |(current, _)| score > *current) {
                best = Some((score, selected(&op, id, index)));
            }
        }
    }
    if let Some((_, goal)) = best {
        Ok(goal)
    } else {
        bail!("没有技能已解锁、等级已满且下一级专精材料齐全的干员")
    }
}
