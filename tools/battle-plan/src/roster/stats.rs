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
    pub respawn: i32,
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
            "RESPAWN_TIME" | "respawn_time" => &mut self.respawn,
            "ATTACK_SPEED" | "attack_speed" => &mut self.speed,
            "BLOCK_CNT" | "block_cnt" => &mut self.block,
            _ => anyhow::bail!("unsupported_flat_attribute:{key}"),
        };
        *field = (*field).checked_add(value as i32).context("干员加成超限")?;
        Ok(())
    }

    pub fn read(
        pkg: &Package,
        row: Record<'_>,
        m: &Member,
        module: Option<Record<'_>>,
        favor_phase: Option<i64>,
        gaps: &mut Vec<String>,
    ) -> Result<Self> {
        let mut bonus = Self::default();
        if let Some(phase) = favor_phase {
            favor_bonus(row, phase, &mut bonus)?;
        }
        for (index, rank) in row
            .records("PotentialRanks")
            .take(usize::from(m.potential_rank.unwrap_or(0)))
            .enumerate()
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
                    gaps.push(format!("potential:{}:formula", index + 1));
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
        if let Some(data) = module {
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
pub(crate) fn equivalent_points(pkg: &Package, phase: i64, required: Option<u32>) -> Result<u32> {
    let root = pkg.root("favor_table").context("无法读取信赖表")?;
    let max = root.i64("MaxFavor").context("缺少信赖上限")?;
    let points = root
        .records("FavorFrames")
        .filter_map(|r| r.table("Data"))
        .filter(|r| r.i64("BattlePhase").unwrap_or_default() == phase)
        .filter_map(|r| u32::try_from(r.i64("FavorPoint").unwrap_or_default()).ok())
        .min()
        .context("信赖战斗档位不存在")?
        .max(required.unwrap_or_default());
    ensure!(
        i64::from(points) <= max && favor(pkg, points)?.1 == phase,
        "信赖战斗档位无法满足模组解锁条件"
    );
    Ok(points)
}

pub(crate) fn favor(pkg: &Package, points: u32) -> Result<(i64, i64)> {
    let root = pkg.root("favor_table").context("缺少信赖表")?;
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
    let attrs = super::operators::Attributes::keyframes(row, "FavorKeyFrames", phase)?;
    for (key, attr) in [("MaxHp", "MAX_HP"), ("Atk", "ATK"), ("Def_", "DEF")] {
        bonus.record(attr, attrs.integer(key).context("缺少信赖属性")? as f32)?;
    }
    Ok(())
}

impl Module {
    pub(super) fn phase<'a>(&self, pkg: &'a Package) -> Result<Option<Record<'a>>> {
        if !self.advanced(pkg)? {
            return Ok(None);
        }
        pkg.record("battle_equip_table", "Equips", &self.id)
            .and_then(|record| {
                record
                    .records("Phases")
                    .find(|phase| phase.i64("EquipLevel") == Some(self.level.into()))
            })
            .map(Some)
            .context("已选模组在当前发布中没有对应等级数据")
    }

    pub(crate) fn advanced(&self, pkg: &Package) -> Result<bool> {
        let data = pkg.equipment(&self.id).context("所选模组不在当前发布中")?;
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
