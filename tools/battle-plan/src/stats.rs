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
        .root_record("favor_table", "clz_Torappu_FavorTable")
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
            .record("uniequip_table", "EquipDict", &self.id)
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
