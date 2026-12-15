use crate::input::RosterInput;
use crate::model::{Cell, Placement};
use crate::operator_data::{blackboard_entries, skill_level};
use anyhow::{bail, ensure, Context, Result};
use dtnext_data::{List, Package, Record};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub enum Trigger {
    Auto,
    Manual,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub enum SpType {
    Time,
    Attack,
    Hit,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct SweepingStance {
    pub block: i32,
    pub regen: f64,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct SecondCast {
    pub atk: f64,
    pub speed: f64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Skill {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stance: Option<SweepingStance>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub second_cast: Option<SecondCast>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<Vec<Cell>>,
    pub max_targets: usize,
    pub trigger: Trigger,
    pub sp_type: SpType,
    pub initial_sp: f64,
    pub sp_cost: f64,
    pub duration: f64,
    pub atk_bonus: f64,
    pub def_bonus: f64,
    pub attack_scale: f64,
    pub attack_speed_bonus: f64,
    pub hits: i32,
    pub dp: i32,
}

#[derive(Clone, Copy)]
pub struct DpUpkeep {
    pub amount: f32,
    pub interval: f64,
    pub shield_cost: Option<f32>,
}

impl DpUpkeep {
    pub fn rate(self) -> f64 {
        f64::from(self.amount) / self.interval
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Operator {
    pub inst_id: i32,
    pub char_id: String,
    pub name: String,
    pub skin_id: String,
    pub tmpl_id: Option<String>,
    pub has_alternate_forms: bool,
    pub level: i32,
    pub phase: i32,
    pub potential_rank: i32,
    pub favor_percent: i32,
    pub favor_battle_phase: i32,
    pub skill_index: i32,
    pub skill_id: Option<String>,
    pub skill_level: i32,
    pub skill_name: Option<String>,
    pub module_id: Option<String>,
    pub module_level: i32,
    pub profession: String,
    pub sub_profession: String,
    pub placement: Placement,
    pub hp: f64,
    pub atk: f64,
    pub def: f64,
    pub res: f64,
    pub attack_interval: f64,
    pub attack_speed: f64,
    pub cost: i32,
    pub block: i32,
    pub redeploy: f64,
    pub heals: bool,
    pub arts: bool,
    pub hits_air: bool,
    pub can_attack: bool,
    pub range: Vec<Cell>,
    pub skill: Option<Skill>,
    pub limitations: Vec<String>,
}

fn one() -> i32 {
    1
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Owned {
    char_id: String,
    #[serde(alias = "charInstId")]
    inst_id: Option<i32>,
    #[serde(default = "one")]
    level: i32,
    #[serde(default, alias = "evolvePhase")]
    phase: i32,
    #[serde(default)]
    potential_rank: i32,
    favor_point: Option<f64>,
    favor_percent: Option<i32>,
    favor_battle_phase: Option<i32>,
    #[serde(alias = "skin")]
    skin_id: Option<String>,
    tmpl_id: Option<String>,
    skill_index: Option<i32>,
    skill_id: Option<String>,
    skill_level: Option<i32>,
    #[serde(alias = "uniequipId")]
    module_id: Option<String>,
    #[serde(alias = "uniequipLevel")]
    module_level: Option<i32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CharacterSave {
    char_id: String,
    inst_id: Option<i32>,
    level: i32,
    evolve_phase: i32,
    #[serde(default)]
    potential_rank: i32,
    #[serde(default)]
    favor_point: f64,
    #[serde(default = "one")]
    main_skill_lvl: i32,
    current_tmpl: Option<String>,
    #[serde(default)]
    tmpl: Option<BTreeMap<String, SavedBuild>>,
    #[serde(flatten)]
    build: SavedBuild,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedBuild {
    #[serde(alias = "skin")]
    skin_id: Option<String>,
    default_skill_index: Option<i32>,
    skills: Option<Vec<SavedSkill>>,
    current_equip: Option<String>,
    equip: Option<BTreeMap<String, Value>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedSkill {
    skill_id: String,
    unlock: Value,
    #[serde(default)]
    specialize_level: i32,
}

fn flag(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(value) => Some(*value),
        Value::Number(value) => match value.as_i64()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        _ => None,
    }
}

fn read_character(inst: &str, raw: &Value, requested_skill: Option<i32>) -> Result<Owned> {
    let saved = CharacterSave::deserialize(raw)?;
    let inst_id: i32 = inst.parse().context("干员实例键必须是正整数")?;
    ensure!(
        saved.inst_id.unwrap_or(inst_id) == inst_id,
        "instId 与存档键 {inst} 不同"
    );
    let tmpl_id = saved.current_tmpl.filter(|id| !id.is_empty());
    let build = match &tmpl_id {
        Some(id) => saved
            .tmpl
            .as_ref()
            .and_then(|map| map.get(id))
            .with_context(|| format!("当前形态 {id} 缺少练度"))?,
        None => &saved.build,
    };
    let skills = build.skills.as_deref().unwrap_or_default();
    let selected = requested_skill.or(build.default_skill_index.filter(|&index| index != -1));
    let index = selected.unwrap_or_else(|| {
        skills
            .iter()
            .position(|skill| flag(&skill.unlock) == Some(true))
            .map_or(-1, |index| index as i32)
    });
    let learned = if index >= 0 {
        ensure!(index <= 2, "技能索引 {index} 超出可编队技能槽");
        let entry = skills.get(index as usize).with_context(|| {
            format!("当前形态缺少所选技能槽 {} 的存档数据", i64::from(index) + 1)
        })?;
        ensure!(
            flag(&entry.unlock) == Some(true),
            "所选技能 {} 尚未解锁",
            entry.skill_id
        );
        ensure!(
            (0..=3).contains(&entry.specialize_level)
                && (1..=7).contains(&saved.main_skill_lvl)
                && (entry.specialize_level == 0 || saved.main_skill_lvl == 7),
            "通用技能等级或专精无效"
        );
        Some(entry)
    } else {
        ensure!(index == -1, "技能索引不能小于 -1");
        None
    };
    let module_id = build
        .current_equip
        .as_ref()
        .filter(|id| !id.is_empty())
        .cloned();
    let mut module_level = None;
    if let Some(id) = &module_id {
        let equip = build
            .equip
            .as_ref()
            .and_then(|map| map.get(id))
            .context("所选模组缺少存档数据")?;
        ensure!(
            flag(&equip["locked"]) == Some(false)
                && equip.get("hide").is_none_or(|value| flag(value) == Some(false)),
            "所选模组 {id} 缺少解锁记录、尚未解锁或隐藏"
        );
        module_level = Some(i32::try_from(
            equip["level"].as_i64().context("存档缺少模组等级")?,
        )?);
    }
    Ok(Owned {
        char_id: saved.char_id,
        inst_id: Some(inst_id),
        level: saved.level,
        phase: saved.evolve_phase,
        potential_rank: saved.potential_rank,
        favor_point: Some(saved.favor_point),
        favor_percent: None,
        favor_battle_phase: None,
        skin_id: build.skin_id.clone(),
        tmpl_id,
        skill_index: Some(index),
        skill_id: learned.map(|s| s.skill_id.clone()),
        skill_level: learned.map(|s| saved.main_skill_lvl + s.specialize_level),
        module_id,
        module_level,
    })
}

#[derive(Deserialize)]
struct AttackRange {
    direction: i32,
    grids: Vec<Cell>,
}

#[derive(Clone, Copy)]
struct Favor {
    points: i64,
    percent: i32,
    phase: i32,
}

struct Tables<'a> {
    pkg: &'a Package,
    ranges: BTreeMap<String, AttackRange>,
    favor: Vec<Favor>,
}

impl<'a> Tables<'a> {
    fn new(pkg: &'a Package) -> Result<Self> {
        let bytes = pkg
            .table("range_table")
            .and_then(|table| table.json.as_ref())
            .context("内容包缺少 range_table JSON")?;
        let ranges = dtnext_json::from_slice(bytes).context("读取 range_table")?;
        let frames = pkg
            .root_record("favor_table", "clz_Torappu_FavorTable")
            .and_then(|table| table.list("FavorFrames"))
            .context("内容包缺少信赖数据")?;
        let favor: Vec<_> = records(Some(frames))
            .filter_map(|row| {
                let data = row.table("Data")?;
                Some(Favor {
                    points: data.i64("FavorPoint").unwrap_or_default(),
                    percent: data.i64("Percent").unwrap_or_default() as i32,
                    phase: data.i64("BattlePhase").unwrap_or_default() as i32,
                })
            })
            .collect();
        ensure!(
            favor.first().is_some_and(|row| row.percent == 0)
                && favor.last().is_some_and(|row| row.percent == 200),
            "内容包信赖表不完整"
        );
        Ok(Self { pkg, ranges, favor })
    }

    fn favor(&self, owned: &Owned) -> Result<Favor> {
        ensure!(
            usize::from(owned.favor_point.is_some())
                + usize::from(owned.favor_percent.is_some())
                + usize::from(owned.favor_battle_phase.is_some())
                <= 1,
            "信赖点数、显示百分比和战斗信赖档位只能指定一项"
        );
        if let Some(phase) = owned.favor_battle_phase {
            return self
                .favor
                .iter()
                .find(|row| row.phase == phase)
                .copied()
                .context("favorBattlePhase 超出当前信赖表");
        }
        if let Some(percent) = owned.favor_percent {
            return self
                .favor
                .iter()
                .find(|frame| frame.percent == percent)
                .copied()
                .context("favorPercent 超出当前信赖表");
        }
        let points = owned.favor_point.unwrap_or(0.0);
        ensure!(
            points.is_finite() && points >= 0.0,
            "favorPoint 必须是非负有限数"
        );
        self.favor
            .iter()
            .rev()
            .find(|frame| frame.points as f64 <= points)
            .copied()
            .context("缺少信赖档位")
    }
}

/// 保留默认配置，并只枚举存档在当前形态下实际解锁的技能及各自专精。
pub fn skill_options(
    pkg: &Package,
    save: &RosterInput,
    roster: &[Operator],
) -> Result<Vec<Vec<Operator>>> {
    let mut options: Vec<_> = roster.iter().map(|op| vec![op.clone()]).collect();
    let Some(chars) = &save.chars else {
        return Ok(options);
    };
    let tables = Tables::new(pkg)?;
    for (op, choices) in roster.iter().zip(&mut options) {
        let key = op.inst_id.to_string();
        let raw = chars.get(&key).context("缺少已验证的干员实例")?;
        let build = match &op.tmpl_id {
            Some(id) => &raw["tmpl"][id],
            None => raw,
        };
        for (i, slot) in build["skills"].as_array().into_iter().flatten().enumerate() {
            if i > 2 || i as i32 == op.skill_index || flag(&slot["unlock"]) != Some(true) {
                continue;
            }
            let owned = read_character(&key, raw, Some(i as i32))?;
            choices.push(
                build_operator(&tables, owned)
                    .with_context(|| format!("{} S{}", op.name, i + 1))?,
            );
        }
    }
    Ok(options)
}

pub fn load_roster(pkg: &Package, save: &RosterInput) -> Result<Vec<Operator>> {
    let tables = Tables::new(pkg)?;
    let mut roster = Vec::new();
    if let Some(entries) = &save.explicit {
        for (i, raw) in entries.iter().enumerate() {
            let mut owned =
                Owned::deserialize(raw).with_context(|| format!("名单第 {} 项", i + 1))?;
            owned.inst_id.get_or_insert(i32::try_from(i + 1)?);
            let id = owned.char_id.clone();
            let operator = build_operator(&tables, owned).with_context(|| format!("干员 {id}"))?;
            roster.push(operator);
        }
    } else {
        let chars = save
            .chars
            .as_ref()
            .context("需要 syncData.user、含 troop.chars 的存档、troop 分区或 roster 数组")?;
        for (key, raw) in chars {
            let build = || build_operator(&tables, read_character(key, raw, None)?);
            roster.push(build().with_context(|| format!("干员实例 {key} ({})", raw["charId"]))?);
        }
    }
    ensure!(
        !roster.is_empty(),
        "干员名单为空，请传入至少含一名干员的 troop.chars 或 roster 数组"
    );
    roster.sort_by_key(|unit| unit.inst_id);
    let mut ids = BTreeSet::new();
    let mut chars = BTreeSet::new();
    for unit in &roster {
        ensure!(ids.insert(unit.inst_id), "名单中实例 {} 重复", unit.inst_id);
        ensure!(
            chars.insert(unit.char_id.as_str()),
            "名单中干员 {} 重复",
            unit.char_id
        );
    }
    Ok(roster)
}

fn records(list: Option<List<'_>>) -> impl Iterator<Item = Record<'_>> {
    list.into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |i| list.table(i)))
}

fn blackboard<'a>(row: Record<'a>, key: &str) -> BTreeMap<&'a str, f64> {
    blackboard_entries(Some(row), key)
        .map(|(key, value)| (key, value.unwrap_or_default()))
        .collect()
}

fn available(row: Option<Record<'_>>, phase: i32, level: i32) -> bool {
    row.is_some_and(|r| {
        (i64::from(phase), i64::from(level))
            >= (
                r.i64("Phase").unwrap_or_default(),
                r.i64("Level").unwrap_or(1),
            )
    })
}

// The FlatBuffer stores complete attributes and favor deltas in different classes (Def vs Def_).
#[derive(Default)]
struct Stats {
    hp: f64,
    atk: f64,
    def: f64,
    res: f64,
    cost: f64,
    block: f64,
    speed: f64,
    interval: f64,
    redeploy: f64,
}

impl Stats {
    fn add_frames(&mut self, frames: List<'_>, level: i32) -> Result<()> {
        let first = frames.table(0).context("缺少属性帧")?;
        let last = frames.table(frames.len() - 1).context("缺少最终属性帧")?;
        let mut before = first;
        let mut after = last;
        for frame in records(Some(frames)) {
            let key = frame.i64("Level").unwrap_or_default();
            if key <= i64::from(level) {
                before = frame;
            }
            if key >= i64::from(level) {
                after = frame;
                break;
            }
        }
        let lo = before.i64("Level").unwrap_or_default() as f64;
        let hi = after.i64("Level").unwrap_or_default() as f64;
        let t = if hi > lo {
            ((f64::from(level) - lo) / (hi - lo)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let a = before.table("Data").context("缺少属性帧数据")?;
        let b = after.table("Data").context("缺少属性帧数据")?;
        let value = |key: &str, integral: bool| {
            let read = |r: Record<'_>| {
                r.i64(key)
                    .map(|x| x as f64)
                    .or_else(|| r.f32(key).map(f64::from))
                    .unwrap_or_default()
            };
            let x = read(a) + (read(b) - read(a)) * t;
            if integral {
                x.round()
            } else {
                x
            }
        };
        self.hp += value("MaxHp", true);
        self.atk += value("Atk", true);
        self.def += value(
            if a.class_name().ends_with("DeltaData") {
                "Def_"
            } else {
                "Def"
            },
            true,
        );
        self.res += value("MagicResistance", false);
        self.cost += value("Cost", true);
        self.block += value("BlockCnt", true);
        self.speed += value("AttackSpeed", false);
        self.interval += value("BaseAttackTime", false);
        self.redeploy += value("RespawnTime", true);
        Ok(())
    }

    fn add_flat(&mut self, key: &str, value: f64) -> bool {
        let field = match key {
            "max_hp" => &mut self.hp,
            "atk" => &mut self.atk,
            "def" => &mut self.def,
            "magic_resistance" => &mut self.res,
            "cost" => &mut self.cost,
            "block_cnt" => &mut self.block,
            "attack_speed" => &mut self.speed,
            "base_attack_time" => &mut self.interval,
            "respawn_time" => &mut self.redeploy,
            _ => return false,
        };
        *field += value;
        true
    }
}

fn apply_potential(
    pkg: &Package,
    char_data: Record<'_>,
    rank: i32,
    stats: &mut Stats,
    notes: &mut Vec<String>,
) -> Result<()> {
    let ranks = char_data.list("PotentialRanks");
    ensure!(
        rank >= 0 && rank as usize <= ranks.map_or(0, |v| v.len()),
        "潜能超过该干员上限"
    );
    for potential in records(ranks).take(rank as usize) {
        let attributes = potential
            .table("Buff")
            .and_then(|buff| buff.table("Attributes"));
        for modifier in records(attributes.and_then(|attr| attr.list("AttributeModifiers"))) {
            let ty = modifier.i64("AttributeType").unwrap_or_default();
            let key = pkg
                .enum_name("enum__Torappu_AttributeType", ty)
                .unwrap_or("UNKNOWN")
                .to_ascii_lowercase();
            let value = modifier.f32("Value").unwrap_or_default().into();
            if modifier.i64("FormulaItem").unwrap_or_default() != 0 || !stats.add_flat(&key, value)
            {
                notes.push(format!("未模拟潜能属性 {key} 的修正"));
            }
        }
    }
    Ok(())
}

fn active_module(
    pkg: &Package,
    owned: &Owned,
    stats: &mut Stats,
    notes: &mut Vec<String>,
) -> Result<(Option<String>, i32)> {
    let Some(id) = owned.module_id.as_deref().filter(|id| !id.is_empty()) else {
        ensure!(
            owned.module_level.unwrap_or_default() == 0,
            "模组等级缺少对应模组 ID"
        );
        return Ok((None, 0));
    };
    let info = pkg
        .record("uniequip_table", "EquipDict", id)
        .with_context(|| format!("当前内容包无模组 {id}"))?;
    let form = owned.tmpl_id.as_deref().unwrap_or(&owned.char_id);
    ensure!(
        info.str("CharId") == Some(owned.char_id.as_str())
            && info
                .str("TmplId")
                .filter(|s| !s.is_empty())
                .unwrap_or(&owned.char_id)
                == form,
        "模组 {id} 不属于所选干员形态"
    );
    let level = owned.module_level.unwrap_or(1);
    if info.i64("Type").unwrap_or_default() == 0 {
        ensure!(level == 1, "初始证章不能升级");
        return Ok((None, 0));
    }
    ensure!(
        level >= 1
            && owned.phase >= info.i64("UnlockEvolvePhase").unwrap_or_default() as i32
            && owned.level >= info.i64("UnlockLevel").unwrap_or_default() as i32,
        "模组 {id} 练度不足"
    );
    let phases = pkg
        .record("battle_equip_table", "Equips", id)
        .and_then(|data| data.list("Phases"))
        .with_context(|| format!("缺少模组 {id} 的战斗数据"))?;
    let data = records(Some(phases))
        .find(|p| p.i64("EquipLevel") == Some(i64::from(level)))
        .with_context(|| format!("模组 {id} 没有等级 {level}"))?;
    for (key, value) in blackboard(data, "AttributeBlackboard") {
        if !stats.add_flat(key, value) {
            notes.push(format!("未模拟模组属性 {key}"));
        }
    }
    if data.list("Parts").is_some_and(|parts| !parts.is_empty()) {
        notes.push(format!("模组 {id} 的分支特性与天赋替换未模拟"));
    }
    Ok((Some(id.to_string()), level))
}

fn modeled_skill(tables: &Tables<'_>, id: &str, level: Record<'_>) -> Option<Skill> {
    let name = level.str("Name")?;
    let sp = level.table("SpData")?;
    let trigger = match level.i64("SkillType")? {
        1 => Trigger::Manual,
        2 => Trigger::Auto,
        _ => return None,
    };
    let sp_type = match sp.i64("SpType")? {
        1 => SpType::Time,
        2 => SpType::Attack,
        4 => SpType::Hit,
        _ => return None,
    };
    let bb = blackboard(level, "Blackboard");
    let mut skill = Skill {
        stance: None,
        second_cast: None,
        range: None,
        max_targets: 1,
        trigger,
        sp_type,
        initial_sp: sp.i64("InitSp").unwrap_or_default() as f64,
        sp_cost: sp.i64("SpCost")? as f64,
        duration: f64::from(level.f32("Duration").unwrap_or_default()),
        atk_bonus: 0.0,
        def_bonus: 0.0,
        attack_speed_bonus: 0.0,
        attack_scale: 1.0,
        hits: 1,
        dp: 0,
    };
    if skill.sp_cost <= 0.0
        || sp.i64("MaxChargeTime").unwrap_or(1) > 1
        || level.i64("DurationType").unwrap_or_default() != 0
    {
        return None;
    }
    let prefab = level.str("PrefabId").unwrap_or("");
    if matches!(id, "skchr_thorns_3" | "skchr_huang_2" | "skchr_svrash_3") {
        let range = tables.ranges.get(level.str("RangeId")?)?;
        if range.direction != 1 || range.grids.is_empty() {
            return None;
        }
        skill.range = Some(range.grids.clone());
        skill.atk_bonus = *bb.get("atk")?;
        match id {
            "skchr_thorns_3" if skill.duration > 0.0 && bb.get("thorns_s_3[b].duration") == Some(&-1.0) => {
                skill.attack_speed_bonus = *bb.get("attack_speed")?;
                skill.second_cast = Some(SecondCast {
                    atk: *bb.get("thorns_s_3[b].atk")?,
                    speed: *bb.get("thorns_s_3[b].attack_speed")?,
                });
            }
            "skchr_huang_2" if skill.duration == -1.0 => skill.def_bonus = *bb.get("def")?,
            "skchr_svrash_3" if skill.duration > 0.0 => {
                skill.def_bonus = *bb.get("def")?;
                skill.max_targets = *bb.get("attack@max_target")? as usize;
                if skill.max_targets == 0 {
                    return None;
                }
            }
            _ => return None,
        }
    } else if id == "skchr_f12yin_2" && level.str("RangeId") == Some("0-1") {
        skill.atk_bonus = *bb.get("atk")?;
        skill.def_bonus = *bb.get("def")?;
        skill.stance = Some(SweepingStance {
            block: *bb.get("block_cnt")? as i32,
            regen: *bb.get("hp_recovery_per_sec_by_max_hp_ratio")?,
        });
    } else if prefab == "skcom_charge_cost" && skill.duration == 0.0 {
        skill.dp = *bb.get("cost")? as i32;
    } else if (id == "skchr_kroos_1" || name.starts_with("强力击·")) && skill.duration == 0.0 {
        skill.attack_scale = *bb.get("atk_scale")?;
        skill.hits = bb.get("times").copied().unwrap_or(1.0) as i32;
    } else if skill.duration > 0.0
        && (matches!(
            prefab,
            "skcom_atk_up"
                | "skcom_heal_up"
                | "skcom_quickattack"
                | "skcom_attack_speed_up"
                | "skcom_def_up"
                | "skcom_heal_rage"
        ) || name.starts_with("攻击力强化·"))
    {
        if !bb
            .keys()
            .all(|&key| matches!(key, "atk" | "def" | "attack_speed"))
        {
            return None;
        }
        skill.atk_bonus = bb.get("atk").copied().unwrap_or_default();
        skill.def_bonus = bb.get("def").copied().unwrap_or_default();
        skill.attack_speed_bonus = bb.get("attack_speed").copied().unwrap_or_default();
    } else {
        return None;
    }
    Some(skill)
}

struct SelectedSkill {
    index: i32,
    id: Option<String>,
    name: Option<String>,
    level: i32,
    effect: Option<Skill>,
}

fn select_skill(
    tables: &Tables<'_>,
    character: Record<'_>,
    owned: &Owned,
    notes: &mut Vec<String>,
) -> Result<SelectedSkill> {
    let pkg = tables.pkg;
    let slots = character.list("Skills");
    let by_id = |id| {
        records(slots)
            .position(|r| r.str("SkillId") == Some(id))
            .map(|i| i as i32)
    };
    let index = match (owned.skill_index, owned.skill_id.as_deref()) {
        (Some(i), _) => i,
        (None, Some(id)) => by_id(id).with_context(|| format!("没有技能 {id}"))?,
        (None, None) => records(slots)
            .position(|r| available(r.table("InitialUnlockCond"), owned.phase, owned.level))
            .map_or(-1, |i| i as i32),
    };
    if index == -1 {
        ensure!(
            owned.skill_id.is_none() && owned.skill_level.unwrap_or_default() == 0,
            "无技能干员不能指定技能或等级"
        );
        return Ok(SelectedSkill {
            index,
            id: None,
            name: None,
            level: 0,
            effect: None,
        });
    }
    ensure!(index >= 0, "技能索引不能小于 -1");
    let slot = slots
        .and_then(|s| s.table(index as usize))
        .context("技能索引超出当前形态")?;
    ensure!(
        available(slot.table("InitialUnlockCond"), owned.phase, owned.level),
        "当前练度尚未解锁所选技能"
    );
    let id = slot.str("SkillId").context("技能槽缺少 ID")?;
    ensure!(
        owned.skill_id.as_deref().unwrap_or(id) == id,
        "存档技能与内容包槽位不一致"
    );
    let level = owned.skill_level.unwrap_or(1);
    ensure!((1..=10).contains(&level), "技能等级必须在 1 至 10 之间");
    for next in 2..=level {
        let unlock = if next <= 7 {
            character
                .list("AllSkillLvlup")
                .and_then(|list| list.table((next - 2) as usize))
        } else {
            slot.list("SpecializeLevelUpData")
                .and_then(|list| list.table((next - 8) as usize))
        };
        ensure!(
            available(
                unlock.and_then(|r| r.table("UnlockCond")),
                owned.phase,
                owned.level
            ),
            "当前练度不能使用 {next} 级技能 {id}"
        );
    }
    let record = skill_level(pkg, id, level)
        .with_context(|| format!("技能 {id} 缺少 {level} 级数据"))?;
    let name = record.str("Name").unwrap_or(id);
    let effect = modeled_skill(tables, id, record);
    if effect.as_ref().is_some_and(|s| s.stance.is_some()) {
        notes.push(format!("技能「{name}」只搜索首次切换并保持架势，按阻挡目标计算群攻"));
    }
    if effect.is_none() {
        if id.starts_with("skcom_assist_cost") {
            notes.push(format!(
                "技能「{name}」持续回费并停止攻击与阻挡，本次模拟未施放"
            ));
        } else {
            notes.push(format!("技能「{name}」的专属效果未模拟"));
        }
    }
    Ok(SelectedSkill {
        index,
        id: Some(id.to_owned()),
        name: Some(name.to_owned()),
        level,
        effect,
    })
}

fn apply_talents(
    character: Record<'_>,
    owned: &Owned,
    stats: &mut Stats,
    skill: &mut Option<Skill>,
    notes: &mut Vec<String>,
) {
    for bundle in records(character.list("Talents")) {
        let eligible = records(bundle.list("Candidates")).filter(|row| {
            available(row.table("UnlockCondition"), owned.phase, owned.level)
                && row.i64("RequiredPotentialRank").unwrap_or_default()
                    <= i64::from(owned.potential_rank)
        });
        let Some(talent) = eligible.last() else {
            continue;
        };
        let bb = blackboard(talent, "Blackboard");
        let name = talent.str("Name").unwrap_or("无名天赋");
        // These specific talents affect the owner unconditionally. Other blackboards can apply the
        // same keys to enemies, allies or only after an event.
        match (owned.char_id.as_str(), name) {
            ("char_123_fang", "轻量化") => {
                stats.cost += bb.get("cost").copied().unwrap_or_default()
            }
            ("char_208_melan" | "char_192_falco", "攻击提升")
            | ("char_120_hibisc", "治疗力提升") => {
                stats.atk *= 1.0 + bb.get("atk").copied().unwrap_or_default()
            }
            ("char_122_beagle", "防御提升") => {
                stats.def *= 1.0 + bb.get("def").copied().unwrap_or_default()
            }
            ("char_121_lava", "快速技能使用") => {
                if let Some(skill) = skill {
                    skill.initial_sp = (skill.initial_sp
                        + bb.get("sp").copied().unwrap_or_default())
                    .min(skill.sp_cost);
                }
            }
            _ => notes.push(format!("天赋「{name}」未模拟")),
        }
    }
}

fn verified_skin(pkg: &Package, owned: &Owned, form: &str, notes: &mut Vec<String>) -> String {
    let base = owned.char_id.as_str();
    let matches = |id: &str| {
        pkg.record("skin_table", "CharSkins", id)
            .is_some_and(|skin| {
                skin.str("CharId") == Some(base)
                    && skin
                        .str("TmplId")
                        .filter(|id| !id.is_empty())
                        .unwrap_or(base)
                        == form
            })
    };
    let selected = owned.skin_id.as_deref().filter(|id| !id.is_empty());
    if let Some(id) = selected.filter(|id| matches(id)) {
        return id.to_owned();
    }
    // Patch skins retain the base charId in SkinDB. Their initial skin can be #2 instead of #1.
    let initial = if base == form {
        Some(format!("{base}#1"))
    } else {
        let root = pkg.root_record("skin_table", "clz_Torappu_SkinTable");
        let entry = records(root.and_then(|r| r.list("BuildinPatchMap")))
            .find(|r| r.str("Key") == Some(base));
        records(entry.and_then(|r| r.list("Value")))
            .find(|r| r.str("Key") == Some(form))
            .and_then(|r| r.str("Value"))
            .map(str::to_owned)
    };
    if let Some(id) = initial.filter(|id| matches(id)) {
        if let Some(skin) = selected {
            notes.push(format!(
                "皮肤 {skin} 与当前内容包或形态不符，改用已核对的 {id}"
            ));
        }
        return id;
    }
    notes.push("内容包无法核对该形态的皮肤，原生复验不可用".to_owned());
    String::new()
}

fn build_operator(tables: &Tables<'_>, owned: Owned) -> Result<Operator> {
    let pkg = tables.pkg;
    let inst_id = owned.inst_id.context("缺少干员实例 ID")?;
    ensure!(inst_id > 0, "干员实例 ID 必须为正数");
    let base = pkg
        .record("character_table", "Characters", &owned.char_id)
        .context("当前内容包没有该干员")?;
    let form = owned.tmpl_id.as_deref().unwrap_or(&owned.char_id);
    let templates = pkg
        .record("char_patch_table", "Infos", &owned.char_id)
        .and_then(|info| info.list("TmplIds"));
    let data = if form == owned.char_id {
        base
    } else {
        let templates = templates.context("该干员没有升变形态")?;
        ensure!(
            (0..templates.len()).any(|i| templates.str(i) == Some(form)),
            "形态 {form} 不属于该干员"
        );
        pkg.record("char_patch_table", "PatchChars", form)
            .context("缺少升变形态的战斗数据")?
    };
    let phase = usize::try_from(owned.phase).context("精英阶段不能为负数")?;
    let phase_data = data
        .list("Phases")
        .and_then(|phases| phases.table(phase))
        .context("精英阶段超出该干员上限")?;
    ensure!(
        (1..=phase_data.i64("MaxLevel").context("当前阶段缺少等级上限")?)
            .contains(&i64::from(owned.level)),
        "当前精英阶段的干员等级无效"
    );
    let mask = u64::try_from(data.i64("Profession").context("干员缺少职业位掩码")?)?;
    ensure!(mask.is_power_of_two(), "无效干员职业位掩码 {mask}");
    let profession = pkg
        .enum_name(
            "enum__Torappu_ProfessionID",
            i64::from(mask.trailing_zeros()),
        )
        .with_context(|| format!("内容包无职业位掩码 {mask} 对应的职业 ID"))?;
    ensure!(
        !matches!(profession, "NONE" | "TOKEN" | "TRAP"),
        "不能将装置或召唤物作为自有干员"
    );
    let sub = data.str("SubProfessionId").context("内容包缺少分支职业")?;
    let placement = match (sub, data.i64("Position")) {
        ("hookmaster" | "pusher", _) | (_, Some(3)) => Placement::All,
        (_, Some(1)) => Placement::Melee,
        (_, Some(2)) => Placement::Ranged,
        _ => bail!("未知的部署类型"),
    };
    let favor = tables.favor(&owned)?;
    let mut stats = Stats::default();
    stats.add_frames(
        phase_data
            .list("AttributesKeyFrames")
            .context("当前阶段缺少属性帧")?,
        owned.level,
    )?;
    if let Some(frames) = data.list("FavorKeyFrames").filter(|f| !f.is_empty()) {
        stats.add_frames(frames, favor.phase)?;
    }
    let mut notes = Vec::new();
    apply_potential(pkg, data, owned.potential_rank, &mut stats, &mut notes)?;
    let (module_id, module_level) = active_module(pkg, &owned, &mut stats, &mut notes)?;
    let mut skill = select_skill(tables, data, &owned, &mut notes)?;
    apply_talents(data, &owned, &mut stats, &mut skill.effect, &mut notes);
    let range_id = phase_data
        .str("RangeId")
        .context("当前阶段缺少攻击范围 ID")?;
    let range = tables
        .ranges
        .get(range_id)
        .with_context(|| format!("缺少攻击范围 {range_id}"))?;
    ensure!(
        range.direction == 1 && !range.grids.is_empty(),
        "攻击范围 {range_id} 缺少面向右方的格子"
    );
    ensure!(
        stats.hp > 0.0 && stats.speed > 0.0 && stats.interval > 0.0 && stats.cost >= 0.0,
        "内容包战斗属性不完整"
    );
    let heals = profession == "MEDIC" && sub != "incantationmedic";
    let arts = profession == "CASTER"
        || matches!(
            sub,
            "artsfghter"
                | "incantationmedic"
                | "slower"
                | "summoner"
                | "underminer"
                | "blessing"
                | "ritualist"
        );
    let disabled = matches!(sub, "bard" | "librator" | "phalanx" | "skybreaker")
        || owned.char_id == "char_376_therex";
    let can_attack = !heals && !disabled;
    let hits_air = can_attack
        && ((profession == "SNIPER" && sub != "bombarder")
            || profession == "CASTER"
            || matches!(
                sub,
                "lord"
                    | "agent"
                    | "tactician"
                    | "shotprotector"
                    | "hookmaster"
                    | "traper"
                    | "alchemist"
                    | "incantationmedic"
                    | "slower"
                    | "summoner"
                    | "underminer"
                    | "blessing"
                    | "ritualist"
                    | "geek"
            ));
    if !matches!(
        sub,
        "pioneer"
            | "bearer"
            | "fearless"
            | "fighter"
            | "protector"
            | "guardian"
            | "artsfghter"
            | "fastshot"
            | "closerange"
            | "corecaster"
            | "physician"
            | "executor"
    ) || disabled
    {
        notes.push(format!("分支 {sub} 的专属攻击、目标或恢复机制未完整模拟"));
    }
    let skin_id = verified_skin(pkg, &owned, form, &mut notes);
    Ok(Operator {
        inst_id,
        char_id: owned.char_id,
        name: data.str("Name").context("缺少干员名称")?.to_owned(),
        skin_id,
        tmpl_id: owned.tmpl_id,
        has_alternate_forms: templates.is_some(),
        level: owned.level,
        phase: owned.phase,
        potential_rank: owned.potential_rank,
        favor_percent: favor.percent,
        favor_battle_phase: favor.phase,
        skill_index: skill.index,
        skill_id: skill.id,
        skill_level: skill.level,
        skill_name: skill.name,
        module_id,
        module_level,
        profession: profession.to_owned(),
        sub_profession: sub.to_owned(),
        placement,
        hp: stats.hp,
        atk: stats.atk,
        def: stats.def,
        res: stats.res,
        attack_speed: stats.speed,
        attack_interval: stats.interval * 100.0 / stats.speed.clamp(10.0, 600.0),
        cost: stats.cost.round() as i32,
        block: if sub == "librator" {
            0
        } else {
            stats.block.round() as i32
        },
        redeploy: stats.redeploy,
        heals,
        arts,
        hits_air,
        can_attack,
        range: range.grids.clone(),
        skill: skill.effect,
        limitations: notes,
    })
}
