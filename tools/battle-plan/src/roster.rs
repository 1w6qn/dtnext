mod stats {
    //! Model documented, unconditional flat attributes only. Complex parts,
    //! summons and modified talents require native validation.
    use super::{Member, Module};
    use anyhow::{Context, Result, ensure};
    use dtnext_data::{Package, Record};

    #[derive(Default)]
    pub(super) struct Bonus {
        pub hp: i32,
        pub attack: i32,
        pub defense: i32,
        pub res: i32,
        pub cost: i32,
        pub speed: i32,
        pub block: i32,
    }
    impl Bonus {
        fn record(&mut self, key: &str, value: f32) -> Result<()> {
            ensure!(
                value.is_finite() && value.abs() <= 100000. && value.fract() == 0.,
                "干员加成不是可表示的整值"
            );
            let field = match key {
                "MAX_HP" | "max_hp" => &mut self.hp,
                "ATK" | "atk" => &mut self.attack,
                "DEF" | "def" => &mut self.defense,
                "MAGIC_RESISTANCE" | "magic_resistance" => &mut self.res,
                "COST" | "cost" => &mut self.cost,
                "ATTACK_SPEED" | "attack_speed" => &mut self.speed,
                "BLOCK_CNT" | "block_cnt" => &mut self.block,
                _ => return Ok(()),
            };
            *field = (*field).checked_add(value as i32).context("干员加成超限")?;
            Ok(())
        }

        pub fn read(pkg: &Package, row: Record<'_>, m: &Member) -> Result<Self> {
            let mut bonus = Self::default();
            if let Some(points) = m.favor_points {
                let (_, phase) = favor(pkg, points)?;
                favor_bonus(row, phase, &mut bonus)?;
            }
            for rank in row
                .records("PotentialRanks")
                .take(usize::from(m.potential_rank.unwrap_or(0)))
            {
                let Some(attrs) = rank.table("Buff").and_then(|b| b.table("Attributes")) else {
                    continue;
                };
                for modifier in attrs.records("AttributeModifiers") {
                    // FlatBuffers omit default-valued scalars, including ADDITION and MAX_HP.
                    let operation = pkg.enum_name(
                        "enum__Torappu_AttributeModifierData_AttributeModifier_FormulaItemType",
                        modifier.i64("FormulaItem").unwrap_or_default(),
                    );
                    if operation != Some("ADDITION")
                        || modifier.bool("LoadFromBlackboard") == Some(true)
                        || modifier.bool("FetchBaseValueFromSourceEntity") == Some(true)
                    {
                        continue;
                    }
                    let key = pkg
                        .enum_name(
                            "enum__Torappu_AttributeType",
                            modifier.i64("AttributeType").unwrap_or_default(),
                        )
                        .context("潜能加成类型不在当前内容包中")?;
                    bonus.record(key, modifier.f32("Value").unwrap_or_default())?;
                }
            }
            if let Some(module) = &m.module
                && module.advanced(pkg)?
            {
                let data = pkg
                    .record("battle_equip_table", "Equips", &module.id)
                    .and_then(|record| {
                        record
                            .records("Phases")
                            .find(|phase| phase.i64("EquipLevel") == Some(module.level.into()))
                    })
                    .context("已选模组在当前发布中没有对应等级数据")?;
                for pair in data.records("AttributeBlackboard") {
                    bonus.record(
                        pair.str("Key").context("缺少模组属性名")?,
                        pair.f32("Value").unwrap_or_default(),
                    )?;
                }
            }
            Ok(bonus)
        }
    }
    /// FavorFrames map actual points to display percent and battle rank.
    /// Per-character FavorKeyFrames clamp by their own last level (not 200%).
    pub(crate) fn favor(pkg: &Package, points: u32) -> Result<(i64, i64)> {
        let root = pkg
            .root("favor_table")
            .context("缺少信赖表")?;
        let selected = root
            .records("FavorFrames")
            .filter_map(|frame| frame.table("Data"))
            .filter(|data| data.i64("FavorPoint").unwrap_or_default() <= i64::from(points))
            .max_by_key(|data| data.i64("FavorPoint").unwrap_or_default())
            .context("无法确定信赖档位")?;
        Ok((
            selected.i64("Percent").unwrap_or_default(),
            selected.i64("BattlePhase").unwrap_or_default(),
        ))
    }

    fn favor_bonus(row: Record<'_>, phase: i64, bonus: &mut Bonus) -> Result<()> {
        let frames = row.records("FavorKeyFrames");
        let level = |r: &Record<'_>| r.i64("Level").unwrap_or_default();
        let before = frames
            .clone()
            .filter(|f| level(f) <= phase)
            .max_by_key(level)
            .context("缺少信赖属性起点")?;
        let after = frames
            .filter(|f| level(f) >= phase)
            .min_by_key(level)
            .unwrap_or(before);
        let (lo, hi) = (level(&before), level(&after));
        let a = before.table("Data").context("缺少起始信赖属性")?;
        let b = after.table("Data").context("缺少终止信赖属性")?;
        let ratio = if hi == lo {
            0.0
        } else {
            (phase - lo) as f64 / (hi - lo) as f64
        };
        for (key, attr) in [("MaxHp", "MAX_HP"), ("Atk", "ATK"), ("Def_", "DEF")] {
            let (x, y) = (
                a.i64(key).unwrap_or_default() as f64,
                b.i64(key).unwrap_or_default() as f64,
            );
            bonus.record(attr, (x + (y - x) * ratio).round() as f32)?;
        }
        Ok(())
    }

    impl Module {
        pub(crate) fn advanced(&self, pkg: &Package) -> Result<bool> {
            let data = pkg
                .equipment(&self.id)
                .context("所选模组不在当前发布中")?;
            match pkg.enum_name(
                "enum__Torappu_UniEquipType",
                data.i64("Type").unwrap_or_default(),
            ) {
                Some("INITIAL") if self.level == 1 => Ok(false),
                Some("ADVANCED") if (1..=3).contains(&self.level) => Ok(true),
                _ => anyhow::bail!("所选模组类型或等级不正确"),
            }
        }
    }
}
mod maxed {
    //! Deterministic full-training trial. Select exactly one normal module per
    //! operator, never stack branches or silently borrow another form's module.
    use super::{Member, Module};
    use anyhow::{Context, Result, ensure};
    use dtnext_data::{Package, Record};
    use std::collections::BTreeMap;

    pub(super) struct Maxed {
        favor: u32,
        modules: BTreeMap<String, (i64, Module)>,
    }
    impl Maxed {
        pub(super) fn load(pkg: &Package) -> Result<Self> {
            let favor = pkg
                .root("favor_table")
                .and_then(|r| r.i64("MaxFavor"))
                .context("缺少本版信赖上限")?
                .try_into()?;
            let mut modules = BTreeMap::<String, (i64, Module)>::new();
            for id in pkg
                .keys("uniequip_table", "EquipDict")
                .context("缺少本版模组表")?
            {
                let entry = pkg
                    .equipment(&id)
                    .context("缺少模组记录")?;
                if entry.bool("IsSpecialEquip") == Some(true)
                    || pkg.enum_name(
                        "enum__Torappu_UniEquipType",
                        entry.i64("Type").unwrap_or_default(),
                    ) != Some("ADVANCED")
                {
                    continue;
                }
                let owner = entry
                    .str("TmplId")
                    .filter(|id| !id.is_empty())
                    .or_else(|| entry.str("CharId"))
                    .context("模组未绑定干员")?;
                let order = entry.i64("CharEquipOrder").unwrap_or(i64::MAX);
                if modules
                    .get(owner)
                    .is_some_and(|(prior, m)| (*prior, &m.id) <= (order, &id))
                {
                    continue;
                }
                let level = pkg
                    .record("battle_equip_table", "Equips", &id)
                    .and_then(|record| {
                        record
                            .records("Phases")
                            .filter_map(|r| r.i64("EquipLevel"))
                            .max()
                    })
                    .with_context(|| format!("缺少模组 {id} 的战斗等级"))?
                    .try_into()?;
                modules.insert(owner.into(), (order, Module { id, level }));
            }
            Ok(Self { favor, modules })
        }

        pub(super) fn apply(&self, row: Record<'_>, m: &mut Member) -> Result<()> {
            m.favor_points = Some(self.favor);
            let potential = row.i64("MaxPotentialLevel").unwrap_or(0);
            ensure!(
                usize::try_from(potential)? <= row.records("PotentialRanks").count(),
                "潜能配置不完整"
            );
            m.potential_rank = Some(potential.try_into()?);
            m.module = self.modules.get(&m.id).map(|(_, m)| m.clone());
            if let Some(slot) = row.records("Skills").next() {
                let max = 1
                    + row.records("AllSkillLvlup").count()
                    + slot.records("SpecializeLevelUpData").count();
                m.skill_level = Some(max.try_into()?);
                m.skill = Some(1);
            } else {
                m.skill_level = None;
                m.skill = None;
            }
            Ok(())
        }
    }
}
pub(crate) use stats::favor;
use crate::source::read_file;
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{Package, Record, resources::sha256};
use dtnext_rules_core::{
    character::{self, ProfileRef},
    equipment, favor::family,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// Native combat clock; all later comparisons use integer frames, not wall time.
pub const FPS: u32 = 30;
pub fn period(base: f32, speed: f32) -> Result<u32> {
    ensure!(
        base.is_finite() && speed.is_finite() && base > 0. && base <= 600. && speed > 0.,
        "invalid_attack_interval"
    );
    Ok(((base * (100. * FPS as f32) / speed.clamp(10., 600.)).round() as u32).max(1))
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Physical,
    Arts,
    Heal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub id: String,
    pub phase: u8,
    pub level: u16,
    #[serde(default)]
    pub skill_level: Option<u8>,
    /// One-based data slot. Omitted in the original S1-only format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<u8>,
    /// Zero-based owned potential upgrades, not the displayed rank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub potential_rank: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<Module>,
    /// Whole favor points, not the displayed percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favor_points: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Module {
    pub id: String,
    pub level: u8,
}

pub enum Roster {
    MaxBase,
    Maxed,
    Selected(Vec<Member>),
}
fn favor_points(ch: &Value) -> Result<Option<u32>> {
    ch.get("favorPoint")
        .filter(|v| !v.is_null())
        .map(|v| {
            let points = v
                .as_f64()
                .filter(|n| n.is_finite() && *n >= 0. && *n <= f64::from(u32::MAX))
                .context("信赖点数不可用")?;
            Ok(points.floor() as u32)
        })
        .transpose()
}

pub(crate) struct OwnedOperator<'a> {
    pub instance: &'a str,
    pub character: &'a Value,
    pub profile: ProfileRef<'a>,
    pub favor_points: Option<u32>,
}

impl OwnedOperator<'_> {
    pub fn module(&self) -> Result<Option<Module>> {
        let profile = self.profile.data;
        let Some(id) = profile.get("currentEquip").and_then(Value::as_str).filter(|id| !id.is_empty()) else {
            return Ok(None);
        };
        let equip = profile.get("equip").and_then(|entries| entries.get(id))
            .with_context(|| format!("已选模组 {id} 不在该职业的模组列表中"))?;
        if equip["hide"] == true || equip["hide"] == 1 {
            return Ok(None);
        }
        ensure!(equip["locked"] != true && equip["locked"] != 1, "模组尚未解锁：{id}");
        let level = equip["level"].as_u64().filter(|n| (1..=3).contains(n))
            .with_context(|| format!("已选模组 {id} 缺少有效等级，请刷新存档"))?;
        Ok(Some(Module { id: id.into(), level: level as u8 }))
    }
}

pub(crate) fn owned_operators<'a>(
    pkg: &Package,
    snapshot: &'a Value,
) -> Result<BTreeMap<String, OwnedOperator<'a>>> {
    let troop = snapshot.get("troop").or_else(|| snapshot.pointer("/user/troop"))
        .context("需要 operators 列表或脱敏的 troop.chars 快照")?;
    let chars = troop["chars"].as_object().context("缺少 troop.chars")?;
    let mut entries = BTreeMap::new();
    let mut points = BTreeMap::new();
    for (instance, ch) in chars {
        let profile = ProfileRef::active(ch.as_object().context("干员数据无效")?)
            .with_context(|| format!("干员实例 {instance} 缺少 charId 或当前职业数据"))?;
        let id = profile.id().to_owned();
        let base = profile.base_id;
        ensure!(character::base_char_id(&id) == base, "干员 {base} 的当前职业 {id} 不匹配");
        ensure!(points.insert(base, favor_points(ch)?).is_none(), "干员实例不唯一：{base}");
        let owned = OwnedOperator { instance, character: ch, profile, favor_points: None };
        ensure!(entries.insert(id, owned).is_none(), "干员职业重复");
    }
    let saved = |id: &str| -> Result<Option<u32>> {
        Ok(points.get(id).copied().flatten().max(favor_points(&troop["charGroup"][id])?))
    };
    for owned in entries.values_mut() {
        let base = owned.profile.base_id;
        owned.favor_points = if let Some(members) = family(pkg, base) {
            members.iter().try_fold(None, |best: Option<u32>, id| {
                saved(id).map(|points| best.max(points))
            })?
        } else {
            saved(base)?
        };
    }
    Ok(entries)
}

impl Roster {
    pub fn read(pkg: &Package, path: Option<&Path>) -> Result<Self> {
        let Some(p) = path else {
            return Ok(Self::MaxBase);
        };
        let bytes = read_file(p, 20 * 1024 * 1024)?;
        let v: Value =
            dtnext_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))?;
        let mut selected = Vec::new();
        if let Some(ops) = v.get("operators") {
            selected =
                serde_json::from_value(ops.clone()).context("operators: 需要 id、phase、level")?;
        } else {
            for (id, owned) in owned_operators(pkg, &v)? {
                let ch = owned.character;
                let phase = ch["evolvePhase"]
                    .as_u64()
                    .context("缺少 evolvePhase")?
                    .try_into()?;
                let level = ch["level"].as_u64().context("缺少 level")?.try_into()?;
                let mut skill_level = ch
                    .get("mainSkillLvl")
                    .filter(|v| !v.is_null())
                    .map(|v| {
                        v.as_u64()
                            .filter(|rank| *rank <= 7)
                            .context("mainSkillLvl 必须为 0–7")
                    })
                    .transpose()?
                    .map(|v| v as u8);
                let index = owned.profile.data
                    .get("defaultSkillIndex")
                    .filter(|v| !v.is_null())
                    .map(|v| {
                        v.as_i64()
                            .filter(|i| (-1..=2).contains(i))
                            .context("defaultSkillIndex 必须为 -1 到 2")
                    })
                    .transpose()?
                    .unwrap_or(0);
                let mut skill = None;
                if index < 0 || owned.profile.skills().is_some_and(|slots| slots.is_empty()) {
                    skill_level = None;
                } else if skill_level.is_some_and(|l| l > 0) {
                    skill = Some((index + 1) as u8);
                    if let Some(slots) = owned.profile.skills() {
                        let slot = slots
                            .get(index as usize)
                            .context("所选技能索引不在实际技能列表中")?;
                        if matches!(slot.get("unlock"),Some(v) if v.as_bool()==Some(false)||v.as_i64()==Some(0))
                        {
                            skill = None;
                            skill_level = None;
                        } else if let Some(m) = slot.get("specializeLevel").filter(|v| !v.is_null())
                        {
                            let mastery = m
                                .as_u64()
                                .filter(|rank| *rank <= 3)
                                .context("specializeLevel 必须为 0–3")?
                                as u8;
                            ensure!(
                                mastery == 0 || skill_level == Some(7),
                                "未达到 7 级的技能不能专精"
                            );
                            skill_level = skill_level.map(|l| l + mastery);
                        }
                    }
                }
                let potential_rank = ch
                    .get("potentialRank")
                    .filter(|v| !v.is_null())
                    .map(|v| {
                        v.as_u64()
                            .filter(|n| *n <= 5)
                            .map(|n| n as u8)
                            .context("potentialRank 必须为 0–5")
                    })
                    .transpose()?;
                selected.push(Member {
                    id,
                    phase,
                    level,
                    skill_level,
                    skill,
                    potential_rank,
                    module: owned.module()?,
                    favor_points: owned.favor_points,
                });
            }
        }
        ensure!(
            !selected.is_empty() && selected.len() <= 2048,
            "编队为空或过大"
        );
        selected.sort_by(|a, b| a.id.cmp(&b.id));
        ensure!(
            selected.windows(2).all(|v| v[0].id != v[1].id),
            "重复干员 ID"
        );
        Ok(Self::Selected(selected))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Income {
    pub amount: i32,
    pub first: u32,
    pub every: u32,
    pub skill_level: u8,
}

#[derive(Clone, Debug, Serialize)]
pub struct Operator {
    pub member: Member,
    pub name: String,
    pub kind: String,
    pub profession: u32,
    pub tile: u8,
    pub hp: i32,
    pub attack: i32,
    pub defense: i32,
    pub res: i32,
    pub cost: i32,
    pub block: u8,
    pub interval: u32,
    pub base_attack_time: f32,
    pub attack_speed: f32,
    pub effect: Effect,
    pub hits: u8,
    pub air: bool,
    pub air_first: bool,
    pub aoe: bool,
    pub range: Vec<(i16, i16)>,
    pub income: Option<Income>,
    pub skill: Option<Skill>,
    pub traits: Traits,
    pub taunt: i32,
}
pub struct OperatorPool {
    pub ops: Vec<Operator>,
    pub omitted: BTreeMap<String, String>,
    pub hash: String,
    pub max_base: bool,
    pub maxed: bool,
}

#[derive(Deserialize)]
struct Range {
    grids: Vec<Offset>,
}
#[derive(Deserialize)]
struct Offset {
    row: i16,
    col: i16,
}

impl OperatorPool {
    pub fn load(pkg: &Package, roster: Roster) -> Result<Self> {
        let table = pkg
            .table("range_table")
            .and_then(|table| table.json())
            .context("missing_range_table")?;
        let ranges: BTreeMap<String, Range> = dtnext_json::from_slice(table)?;
        let max_base = matches!(roster, Roster::MaxBase);
        let maxed = matches!(roster, Roster::Maxed);
        let trial = maxed.then(|| maxed::Maxed::load(pkg)).transpose()?;
        let mut requested = BTreeMap::new();
        match roster {
            Roster::MaxBase | Roster::Maxed => {
                for id in pkg
                    .keys("character_table", "Characters")
                    .context("missing_character_table")?
                {
                    let row = pkg.character(&id).context("invalid_character")?;
                    if !row.is_obtainable_operator(&id) {
                        continue;
                    }
                    let phases = row.list("Phases").context("missing_phases")?;
                    let phase = phases.len().checked_sub(1).context("empty_phases")?;
                    let level = phases
                        .table(phase)
                        .and_then(|r| r.i64("MaxLevel"))
                        .context("missing_level")?;
                    requested.insert(
                        id.clone(),
                        Member {
                            id,
                            phase: phase.try_into()?,
                            level: level.try_into()?,
                            skill_level: row.records("Skills").next().map(|_| 7),
                            skill: None,
                            potential_rank: None,
                            module: None,
                            favor_points: None,
                        },
                    );
                }
            }
            Roster::Selected(members) => {
                let mut bases = BTreeSet::new();
                for m in members {
                    ensure!(
                        bases.insert(character::base_char_id(&m.id).to_owned()),
                        "同一干员不能同时编入多个职业：{}",
                        m.id
                    );
                    requested.insert(m.id.clone(), m);
                }
            }
        }
        let mut omitted = BTreeMap::new();
        let mut ops = Vec::new();
        for (id, mut m) in requested {
            let row = pkg.character_or_patch(&id)
                .with_context(|| format!("未知干员: {id}"))?;
            ensure!(
                row.is_obtainable_operator(&id),
                "不可用的干员: {id}"
            );
            if let Some(trial) = &trial {
                trial
                    .apply(row, &mut m)
                    .with_context(|| format!("满配试算配置不完整: {id}"))?;
            }
            if !max_base {
                validate_slot(pkg, &row, &m).with_context(|| format!("技能配置无效: {id}"))?
            }
            match build(pkg, row, m, &ranges) {
                Ok(op) => ops.push(op),
                Err(err) if max_base || err.to_string().starts_with("unsupported_archetype") => {
                    omitted.insert(id, err.to_string());
                }
                Err(err) => return Err(err.context(format!("干员配置无效: {id}"))),
            }
        }
        ensure!(!ops.is_empty() && ops.len() <= 2048, "没有能建模的可选干员");
        let hash = if maxed {
            sha256(&serde_json::to_vec(&("maxed", &ops, &omitted))?)
        } else {
            sha256(&serde_json::to_vec(&(max_base, &ops, &omitted))?)
        };
        Ok(Self {
            ops,
            omitted,
            hash,
            max_base,
            maxed,
        })
    }
}

fn eligible(slot: &Record<'_>, m: &Member) -> bool {
    character::skill_unlock_requirement(slot)
        .is_some_and(|required| (i64::from(m.phase), i64::from(m.level)) >= required)
}

fn validate_slot(pkg: &Package, row: &Record<'_>, m: &Member) -> Result<()> {
    let grade = (i64::from(m.phase), i64::from(m.level));
    if let Some(rank) = m.potential_rank {
        let cap = character::max_potential_rank(row).context("缺少潜能上限")?;
        ensure!(i64::from(rank) <= cap, "潜能等级超出干员上限");
    }
    if let Some(module) = &m.module {
        let (info, entry) = equipment::lookup(pkg, &module.id).context("所选模组不在当前发布中")?;
        ensure!(info.template_id == m.id, "所选模组与干员职业不符");
        ensure!(grade.0 >= info.show_phase, "干员未达到模组开放阶段");
        if module.advanced(pkg)? {
            ensure!(
                grade.0 >= info.unlock_phase && grade.1 >= info.unlock_level,
                "干员未达到所选模组的解锁等级"
            );
            if let Some(points) = m.favor_points {
                let level = module.level.to_string();
                let need = entry.records("UnlockFavors")
                    .find(|r| r.str("Key") == Some(level.as_str()))
                    .and_then(|r| r.i64("Value"))
                    .context("所选模组缺少对应等级信赖要求")?;
                ensure!(i64::from(points) >= need, "干员未达到所选模组的信赖要求");
            }
        }
    }
    let rank = m.skill_level.unwrap_or_default();
    ensure!(rank <= 10, "技能等级必须为 0–10");
    if rank == 0 {
        ensure!(m.skill.is_none(), "指定 skill 时也请提供正的 skill_level");
        return Ok(());
    }
    let index = m.skill.unwrap_or(1);
    ensure!((1..=3).contains(&index), "skill 应为从 1 开始的技能序号");
    let slot = row
        .records("Skills")
        .nth(usize::from(index - 1))
        .context("没有此技能槽")?;
    ensure!(eligible(&slot, m), "所选技能尚未解锁");
    let key = slot.str("SkillId").context("技能槽未绑定技能")?;
    ensure!(
        pkg.skill(key)
            .and_then(|s| s.list("Levels"))
            .and_then(|s| s.table(usize::from(rank - 1)))
            .is_some(),
        "技能等级不存在"
    );
    let main = character::main_skill_cap(*row, grade).context("技能培养条件缺失")?;
    let mastery = character::unlocked_upgrades(slot.records("SpecializeLevelUpData"), grade)
        .context("技能专精条件缺失")?;
    ensure!(
        i64::from(rank.min(7)) <= main && i64::from(rank.saturating_sub(7)) <= mastery,
        "所需培养阶段未解锁"
    );
    Ok(())
}
#[derive(Default)]
struct NormalAttackTypes(BTreeMap<String, Effect>);

impl NormalAttackTypes {
    fn load(pkg: &Package) -> Self {
        let Some(table) = pkg.root("gamedata_const") else {
            return Self::default();
        };
        Self(
            table
                .records("SubProfessionDamageTypePairs")
                .filter_map(|row| {
                    let id = row.nonempty_str("Key")?;
                    let effect = match row.enum_name("Value", "enum__Torappu_SubProfessionAttackType")? {
                        "PHYSICAL" => Effect::Physical,
                        "MAGICAL" => Effect::Arts,
                        "HEAL" => Effect::Heal,
                        // A baseline NONE does not make this branch an attack model.
                        _ => return None,
                    };
                    Some((id.to_owned(), effect))
                })
                .collect(),
        )
    }
}

fn build(
    pkg: &Package,
    row: Record<'_>,
    member: Member,
    ranges: &BTreeMap<String, Range>,
) -> Result<Operator> {
    let phase = row
        .list("Phases")
        .and_then(|p| p.table(member.phase as usize))
        .context("精英阶段不匹配")?;
    let level = i64::from(member.level);
    ensure!(
        level > 0 && level <= phase.i64("MaxLevel").unwrap_or(0),
        "等级超出精英阶段范围"
    );
    ensure!(
        member.skill_level.is_none_or(|l| l <= 10),
        "技能等级必须为 0–10"
    );
    let kind = row.str("SubProfessionId").context("没有分支职业")?;
    // Baseline damage classification does not establish targeting mechanics.
    // Retain the original positive list of modelled branches.
    let (air, aoe) = match kind {
        "fastshot" | "longrange" | "closerange" | "siegesniper" | "lord" | "corecaster"
        | "slower" | "underminer" | "primcaster" | "funnel" => (true, false),
        "bombarder" => (false, true),
        "aoesniper" | "splashcaster" => (true, true),
        "artsfghter" | "physician" | "ringhealer" | "wandermedic" | "healer" | "centurion"
        | "fighter" | "fearless" | "sword" | "protector" | "guardian" | "pioneer" | "charger"
        | "artsprotector" | "agent" | "shotprotector" | "primguard" | "primprotector"
        | "instructor" | "crusher" => (false, false),
        _ => bail!("unsupported_archetype:{kind}"),
    };
    let effect = pkg
        .cached_projection(|| NormalAttackTypes::load(pkg))
        .0
        .get(kind)
        .copied()
        .with_context(|| format!("unsupported_normal_attack_type:{kind}"))?;
    let tile: u8 = row.i64("Position").unwrap_or_default().try_into()?;
    ensure!((1..=3).contains(&tile), "unsupported_position");
    let frames: Vec<_> = phase.records("AttributesKeyFrames").collect();
    let (lo, hi) = (
        frames
            .iter()
            .rev()
            .find(|f| f.i64("Level").unwrap_or_default() <= level)
            .context("缺少属性下界")?,
        frames
            .iter()
            .find(|f| f.i64("Level").unwrap_or_default() >= level)
            .context("缺少属性上界")?,
    );
    let l = lo.i64("Level").unwrap_or_default();
    let h = hi.i64("Level").unwrap_or_default();
    let a = lo.table("Data").context("缺少属性")?;
    let b = hi.table("Data").context("缺少属性")?;
    let mix = |x: f64, y: f64| {
        if l == h {
            x
        } else {
            x + (y - x) * (level - l) as f64 / (h - l) as f64
        }
    };
    let int = |key| {
        mix(
            a.i64(key).unwrap_or_default() as f64,
            b.i64(key).unwrap_or_default() as f64,
        )
        .round() as i32
    };
    let float = |key| {
        mix(
            a.f32(key).unwrap_or_default() as f64,
            b.f32(key).unwrap_or_default() as f64,
        ) as f32
    };
    let bonus = stats::Bonus::read(pkg, row, &member)?;
    let hp = int("MaxHp").checked_add(bonus.hp).context("生命值超限")?;
    let attack = int("Atk").checked_add(bonus.attack).context("攻击力超限")?;
    let defense = int("Def")
        .checked_add(bonus.defense)
        .context("防御力超限")?;
    let cost = int("Cost").checked_add(bonus.cost).context("费用超限")?;
    let block = u8::try_from(
        int("BlockCnt")
            .checked_add(bonus.block)
            .context("阻挡数超限")?,
    )?;
    let base_attack_time = float("BaseAttackTime");
    let attack_speed = float("AttackSpeed") + bonus.speed as f32;
    let interval = period(base_attack_time, attack_speed)?;
    ensure!(
        hp > 0 && attack > 0 && defense >= 0 && cost >= 0 && block <= 16,
        "invalid_base_stats"
    );
    let range_id = phase.str("RangeId").context("missing_range")?;
    let mut range = ranges
        .get(range_id)
        .context("missing_range_entry")?
        .grids
        .iter()
        .map(|x| (x.row, x.col))
        .collect::<BTreeSet<_>>();
    ensure!(
        range.len() <= 256
            && range
                .iter()
                .all(|(r, c)| r.unsigned_abs() <= 128 && c.unsigned_abs() <= 128),
        "invalid_range"
    );
    if tile & 1 != 0 {
        range.insert((0, 0));
    }
    ensure!(!range.is_empty(), "empty_range");
    let (income, skill) = match selected_skill(pkg, row, &member) {
        Some(Ability::Income(income)) => (Some(income), None),
        Some(Ability::Combat(skill)) => (None, Some(skill)),
        None => (None, None),
    };
    let traits = Traits::load(row, &member)?;
    Ok(Operator {
        member,
        name: row.str("Name").unwrap_or("?").to_owned(),
        kind: kind.to_owned(),
        profession: row.i64("Profession").unwrap_or_default().try_into()?,
        tile,
        hp,
        attack,
        defense,
        cost,
        block,
        interval,
        base_attack_time,
        attack_speed,
        effect,
        air,
        aoe,
        air_first: kind == "fastshot",
        res: (float("MagicResistance").round() as i32)
            .checked_add(bonus.res)
            .context("法抗超限")?,
        hits: match kind {
            "centurion" | "crusher" => block.max(1),
            "ringhealer" => 3,
            _ => 1,
        },
        range: range.into_iter().collect(),
        income,
        skill,
        traits,
        taunt: int("TauntLevel"),
    })
}

// The supported subset is selected by the declared trigger and *entire*
// blackboard shape, not operator identity. No inference from descriptions.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Skill {
    Window {
        id: String,
        first: u32,
        charge: u32,
        duration: u32,
        attack: f32,
        defense: f32,
        speed: f32,
    },
    Strike {
        id: String,
        initial: u32,
        required: u32,
        scale: f32,
        times: u8,
        targets: u8,
    },
}
impl Skill {
    pub fn id(&self) -> &str {
        match self {
            Self::Window { id, .. } | Self::Strike { id, .. } => id,
        }
    }
    pub fn dps_factor(&self) -> f32 {
        match *self {
            Self::Window {
                charge,
                duration,
                attack,
                speed,
                ..
            } => {
                let fraction = duration as f32 / (duration + charge) as f32;
                1. + ((1. + attack) * (1. + speed / 100.) - 1.) * fraction
            }
            Self::Strike {
                required,
                scale,
                times,
                ..
            } => 1. + (scale * f32::from(times) - 1.) / (required + 1) as f32,
        }
    }
}
enum Ability {
    Income(Income),
    Combat(Skill),
}

fn selected_skill(pkg: &Package, row: Record<'_>, m: &Member) -> Option<Ability> {
    let skill_level = m.skill_level?;
    let slot = row
        .records("Skills")
        .nth(usize::from(m.skill.unwrap_or(1).checked_sub(1)?))?;
    if !eligible(&slot, m) {
        return None;
    }
    let key = slot.str("SkillId")?;
    let def = pkg
        .skill(key)?
        .list("Levels")?
        .table(skill_level.checked_sub(1)? as usize)?;
    let sp = def.table("SpData")?;
    let cost = u32::try_from(sp.i64("SpCost")?).ok()?;
    let init = u32::try_from(sp.i64("InitSp").unwrap_or_default()).ok()?;
    if cost == 0 || cost > 600 || init > cost {
        return None;
    }
    let mut vars = BTreeMap::new();
    for arg in def.records("Blackboard") {
        let value = arg.f32("Value").unwrap_or_default();
        if !value.is_finite() || vars.insert(arg.str("Key")?, value).is_some() {
            return None;
        }
    }
    if vars.is_empty() {
        return None;
    }
    let duration = def.f32("Duration").unwrap_or_default();
    let mode = (
        pkg.enum_name("enum__Torappu_SkillType", def.i64("SkillType")?)?,
        pkg.enum_name("enum__Torappu_SpType", sp.i64("SpType")?)?,
    );
    if mode == ("AUTO", "INCREASE_WITH_TIME") {
        let amount = vars.remove("cost")?;
        if duration > 0.
            || !vars.is_empty()
            || amount.fract() != 0.
            || !(1.0..=99.0).contains(&amount)
        {
            return None;
        }
        return Some(Ability::Income(Income {
            amount: amount as i32,
            first: (cost - init) * FPS,
            every: cost * FPS,
            skill_level,
        }));
    }
    if slot.str("OverridePrefabKey").is_some_and(|s| !s.is_empty())
        || sp.i64("MaxChargeTime").unwrap_or(1) != 1
    {
        return None;
    }
    let skill = match mode {
        ("MANUAL", "INCREASE_WITH_TIME") if (0.1..=600.).contains(&duration) => {
            let attack = vars.remove("atk").unwrap_or_default();
            let defense = vars.remove("def").unwrap_or_default();
            let speed = vars.remove("attack_speed").unwrap_or_default();
            if !vars.is_empty()
                || !(0.0..=10.).contains(&attack)
                || !(0.0..=10.).contains(&defense)
                || !(0.0..=500.).contains(&speed)
            {
                return None;
            }
            Skill::Window {
                id: key.into(),
                first: (cost - init) * FPS,
                charge: cost * FPS,
                duration: (duration * FPS as f32).round() as u32,
                attack,
                defense,
                speed,
            }
        }
        ("AUTO", "INCREASE_WHEN_ATTACK") if duration == 0. => {
            let scale = vars.remove("atk_scale")?;
            let times = vars.remove("times").unwrap_or(1.);
            let targets = vars.remove("max_target").unwrap_or(1.);
            if !vars.is_empty()
                || !(0.1..=10.).contains(&scale)
                || [times, targets]
                    .iter()
                    .any(|t| t.fract() != 0. || !(1.0..=16.).contains(t))
            {
                return None;
            }
            Skill::Strike {
                id: key.into(),
                initial: init,
                required: cost,
                scale,
                times: times as u8,
                targets: targets as u8,
            }
        }
        _ => return None,
    };
    Some(Ability::Combat(skill))
}

#[derive(Clone, Debug, Serialize)]
pub struct Traits {
    pub non_blocked: f32,
    pub kill_dp: i32,
    pub hits: u8,
    pub aftershock: f32,
    pub drone: Option<Drone>,
    pub distant_heal: f32,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Drone {
    pub initial: f32,
    pub step: f32,
    pub max: f32,
    pub stacks: u8,
}
impl Traits {
    fn load(row: Record<'_>, m: &Member) -> Result<Self> {
        let kind = row.str("SubProfessionId").context("missing_archetype")?;
        let mut vars = BTreeMap::new();
        if let Some(t) = row.table("Trait") {
            for c in t.records("Candidates") {
                if c.i64("RequiredPotentialRank").unwrap_or_default()
                    > i64::from(m.potential_rank.unwrap_or(0))
                {
                    continue;
                }
                if let Some(u) = c.table("UnlockCondition") {
                    let req = (
                        u.i64("Phase").unwrap_or_default(),
                        u.i64("Level").unwrap_or_default(),
                    );
                    if req > (i64::from(m.phase), i64::from(m.level)) {
                        continue;
                    }
                }
                for kv in c.records("Blackboard") {
                    if let Some(key) = kv.str("Key") {
                        vars.insert(key, kv.f32("Value").unwrap_or_default());
                    }
                }
            }
        }
        let n = |key: &str| -> Result<f32> {
            let v = *vars.get(key).context("missing_trait_value")?;
            ensure!(
                v.is_finite() && (0.0..=64.).contains(&v),
                "invalid_trait_value"
            );
            Ok(v)
        };
        let mut t = Self {
            non_blocked: 1.,
            kill_dp: 0,
            hits: 1,
            aftershock: 0.,
            drone: None,
            distant_heal: 1.,
        };
        match kind {
            "lord" | "instructor" => t.non_blocked = n("atk_scale")?,
            "sword" => t.hits = 2,
            "charger" => t.kill_dp = n("cost")? as i32,
            "bombarder" => t.aftershock = n("attack@append_atk_scale")?,
            "healer" => t.distant_heal = n("heal_scale")?,
            "funnel" => {
                t.drone = Some(Drone {
                    initial: n("init_atk_scale")?,
                    step: n("delta_atk_scale")?,
                    max: n("max_atk_scale")?,
                    stacks: n("max_stack_cnt")? as u8,
                })
            }
            _ => {}
        }
        Ok(t)
    }
}
