use super::operators::{Attributes, eligible};
use super::*;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct ShadowCast {
    pub count: u8,
    pub first_sp: u32,
    pub radius: f32,
    pub prob: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Shadow {
    pub id: String,
    pub skill_id: String,
    pub hp: i32,
    pub attack: i32,
    pub defense: i32,
    pub res: i32,
    pub tile: u8,
    pub capacity: u8,
    pub initial_sp: u32,
    pub cost: u32,
    pub sp_min: u32,
    /// 黑板取值为半开区间，例如 0..3 对应描述的 0–2。
    pub sp_max: u32,
    pub sluggish: u32,
}

impl Shadow {
    pub(super) fn load(pkg: &Package, key: &str, owner: &Member) -> Result<Self> {
        let token = pkg.character(key).context("missing_token")?;
        ensure!(
            token.str("Description") == Some("可攻击维什戴尔攻击范围内的敌人"),
            "target_range"
        );
        let phase = token
            .records("Phases")
            .nth(owner.phase.into())
            .context("phase")?;
        let attrs = Attributes::read(phase, owner.level.into())?;
        let hp = attrs.integer("MaxHp").context("hp")?;
        let attack = attrs.integer("Atk").context("atk")?;
        let defense = attrs.integer("Def").context("def")?;
        let res = attrs.float("MagicResistance").context("res")?.round() as i32;
        let tile = u8::try_from(token.i64("Position").context("tile")?)?;
        let capacity = u8::try_from(attrs.integer("MaxDeployCount").context("capacity")?)?;
        ensure!(
            hp > 0
                && attack > 0
                && defense >= 0
                && (1..=3).contains(&tile)
                && capacity > 0
                && attrs.integer("BlockCnt") == Some(0)
                && attrs.float("SpRecoveryPerSec") == Some(1.),
            "attributes"
        );
        let index = owner.skill.unwrap_or(1).checked_sub(1).context("slot")?;
        let slot = token
            .records("Skills")
            .nth(index.into())
            .context("missing_slot")?;
        ensure!(eligible(&slot, owner), "locked_skill");
        let skill_id = slot.nonempty_str("SkillId").context("skill_id")?;
        let skill = pkg.skill(skill_id).context("missing_skill")?;
        let rank = owner.skill_level.unwrap_or_default();
        let def = skill
            .records("Levels")
            .nth(rank.saturating_sub(1).into())
            .context("rank")?;
        let params = Self::parameters(pkg, def).context("skill_template")?;
        if rank == 0 {
            ensure!(
                token
                    .records("Skills")
                    .all(|s| s.nonempty_str("SkillId") == Some(skill_id))
                    && skill
                        .records("Levels")
                        .all(|s| Self::parameters(pkg, s) == Some(params)),
                "ambiguous_skill"
            );
        }
        let [initial_sp, cost, sp_min, sp_max, sluggish] = params;
        Ok(Self {
            id: key.into(),
            skill_id: skill_id.into(),
            hp,
            attack,
            defense,
            res,
            tile,
            capacity,
            initial_sp,
            cost,
            sp_min,
            sp_max,
            sluggish,
        })
    }

    fn parameters(pkg: &Package, def: Record<'_>) -> Option<[u32; 5]> {
        let sp = def.table("SpData")?;
        if pkg.enum_name("enum__Torappu_SkillType", def.i64("SkillType")?)? != "AUTO"
            || pkg.enum_name("enum__Torappu_SpType", sp.i64("SpType")?)? != "INCREASE_WITH_TIME"
            || pkg.enum_name("enum__Torappu_SkillDurationType", def.i64("DurationType")?)? != "NONE"
            || def.f32("Duration")? != 0.
            || def.nonempty_str("RangeId").is_some()
            || sp.i64("MaxChargeTime")? != 1
            || sp.f32("Increment")? != 1.
        {
            return None;
        }
        let initial = u32::try_from(sp.i64("InitSp")?).ok()?;
        let cost = u32::try_from(sp.i64("SpCost")?).ok()?;
        let mut vars = blackboard(def)?;
        let sluggish = crate::stage::frames(vars.remove("sluggish")?).ok()?;
        let min = vars.remove("sp_min")?;
        let max = vars.remove("sp_max")?;
        if !vars.is_empty()
            || initial > cost
            || cost > 600
            || sluggish == 0
            || min.fract() != 0.
            || max.fract() != 0.
            || min < 0.
            || max <= min
            || max > cost as f32
        {
            return None;
        }
        let (min, max) = (min as u32, max as u32);
        let text = format!(
            "对一名在维什戴尔攻击范围内的敌人造成法术伤害，对其造成{{sluggish}}秒停顿并附着残影，之后获得{min}-{}点技力",
            max - 1
        );
        (description(def.str("Description")?) == text)
            .then_some([initial, cost, min, max, sluggish])
    }
}
