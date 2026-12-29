use super::operators::eligible;
use super::*;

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

pub(super) enum Ability {
    Income(Income),
    Combat(Skill),
}

pub(super) fn selected_skill(pkg: &Package, row: Record<'_>, m: &Member) -> Option<Ability> {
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
