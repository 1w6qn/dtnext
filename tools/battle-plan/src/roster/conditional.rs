use super::skills::bounded_integer;
use super::talents::{Passives, pattern};
use super::*;
use crate::stage::frames;

type Values<'a> = BTreeMap<&'a str, f32>;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Training {
    pub resist_after: u32,
    pub attack_after: u32,
    pub speed_after: u32,
    pub attack: f32,
    pub speed: f32,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct HealingOverTime {
    pub scale: f32,
    pub duration: u32,
    pub stacks: u8,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct ExtraArts {
    pub prob: f32,
    pub scale: f32,
    pub sluggish: u32,
    pub element_scale: f32,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct ArtsDebuff {
    pub res: i32,
    pub addition: i32,
    pub duration: u32,
}

fn ratio(vars: &Values<'_>, key: &str) -> Option<f32> {
    let value = *vars.get(key)?;
    (0. < value && value <= 1.).then_some(value)
}

fn duration(vars: &Values<'_>, key: &str) -> Option<u32> {
    let ticks = frames(*vars.get(key)?).ok()?;
    (ticks > 0).then_some(ticks)
}

impl Training {
    fn read(shape: &str, vars: &Values<'_>) -> Option<Self> {
        match shape {
            "在战场停留#秒后获得抵抗"
                if vars.len() == 2 && vars.get("one_minus_status_resistance") == Some(&-0.5) =>
            {
                Some(Self {
                    resist_after: duration(vars, "interval")?,
                    attack_after: u32::MAX,
                    speed_after: u32::MAX,
                    attack: 0.,
                    speed: 0.,
                })
            }
            "在战场停留#秒后获得抵抗，#秒后攻击力+#%，#秒后攻速+#"
                if vars.len() == 6
                    && vars.get("huang_t_2.one_minus_status_resistance") == Some(&-0.5) =>
            {
                let speed = *vars.get("huang_t_2[e_002_atk_speed].attack_speed")?;
                (speed > 0.).then_some(Self {
                    resist_after: duration(vars, "huang_t_2.interval")?,
                    attack_after: duration(vars, "huang_t_2[e_002_atk].interval")?,
                    speed_after: duration(vars, "huang_t_2[e_002_atk_speed].interval")?,
                    attack: ratio(vars, "huang_t_2[e_002_atk].atk")?,
                    speed,
                })
            }
            _ => None,
        }
    }
}

impl ExtraArts {
    fn read(shape: &str, vars: &Values<'_>) -> Option<Self> {
        let text = shape.strip_prefix("对一个目标发起攻击时，有#%几率额外对攻击范围内一个随机目标造成相当于攻击力#%的法术伤害")?;
        let sluggish = frames(*vars.get("sluggish")?).ok()?;
        let element_scale = match text {
            "" if vars.len() == 3 && sluggish == 0 => 0.,
            "并使其停顿#秒" if vars.len() == 3 && sluggish > 0 => 0.,
            "并使其停顿#秒，若该随机目标处于凋亡损伤爆发期间则同时造成相当于攻击力#%的元素伤害"
                if vars.len() == 4 && sluggish > 0 =>
            {
                ratio(vars, "element_atk_scale")?
            }
            _ => return None,
        };
        Some(Self {
            prob: ratio(vars, "prob")?,
            scale: ratio(vars, "atk_scale")?,
            sluggish,
            element_scale,
        })
    }
}

pub(super) fn replaces_extra_arts(base: Record<'_>, upgraded: Record<'_>) -> bool {
    let read =
        |r: Record<'_>, field: &str| ExtraArts::read(&pattern(r.str(field)?), &blackboard(r)?);
    base.nonempty_str("Name").is_some()
        && base.nonempty_str("Name") == upgraded.nonempty_str("Name")
        && read(base, "Description").is_some()
        && read(upgraded, "UpgradeDescription").is_some()
}

pub(super) fn necrosis(row: Record<'_>, display: &str) -> Option<f32> {
    let vars = blackboard(row)?;
    if row.bool("IsHideTalent") != Some(true)
        || row.i64("TalentIndex") != Some(-1)
        || row.nonempty_str("TokenKey").is_some()
        || row.list("ValidModeIndices").is_some_and(|m| !m.is_empty())
        || vars.len() != 1
        || pattern(display) != "造成法术伤害时附带相当于#%伤害的凋亡损伤"
    {
        return None;
    }
    ratio(&vars, "ep_damage_ratio")
}

impl Passives<'_> {
    pub(super) fn conditional(
        &mut self,
        shape: &str,
        vars: &Values<'_>,
        gaps: &mut Vec<String>,
    ) -> bool {
        if let Some(t) = Training::read(shape, vars) {
            self.training = Some(t);
        } else if let Some(t) = ExtraArts::read(shape, vars) {
            self.extra_arts = Some(t);
        } else if shape == "攻击使目标在#秒内法术抗性-#且受到的法术伤害提高#点"
            && vars.len() == 3
            && let Some(&res) = vars.get("magic_resistance")
            && let Some(&addition) = vars.get("atk_addition")
            && let Some(duration) = duration(vars, "duration")
            && let Some(reduction) = bounded_integer(-res, 100)
            && let Some(addition) = bounded_integer(addition, i32::MAX as u32)
            && let Ok(addition) = i32::try_from(addition)
        {
            self.arts_debuff = Some(ArtsDebuff {
                res: -(reduction as i32),
                addition,
                duration,
            });
        } else if shape == "攻击范围内的友方单位生命上限+#%，且受到的元素损伤降低#%"
            && vars.len() == 2
            && let Some(hp) = ratio(vars, "max_hp")
            && let Some(reduction) = ratio(vars, "ep_damage_resistance")
        {
            self.health_aura = Some((hp, reduction));
            gaps.push("talent:health_aura:elemental_resistance".into());
        } else if shape
            == "普通治疗使目标每秒额外受到一次治疗量和元素损伤回复量为#%的增益治疗，持续#秒（最多叠加#层）"
            && vars.len() == 3
            && let Some(scale) = ratio(vars, "heal_scale")
            && let Some(duration) = duration(vars, "duration")
            && let Some(&stacks) = vars.get("max_stack_cnt")
            && let Some(stacks) = bounded_integer(stacks, u8::MAX.into())
        {
            self.healing_over_time = Some(HealingOverTime {
                scale,
                duration,
                stacks: stacks as u8,
            });
            gaps.push("talent:healing_over_time:elemental_recovery".into());
        } else {
            return false;
        }
        true
    }
}
