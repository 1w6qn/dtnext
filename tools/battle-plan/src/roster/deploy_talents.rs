use super::{blackboard, skills::bounded_integer, talents::pattern};
use crate::stage::frames;
use dtnext_data::Record;
use serde::Serialize;

#[derive(Default, Clone, Copy, Debug, Serialize)]
pub(crate) struct PassiveEffects {
    pub heal: i32,
    pub melee: Option<(u32, f32, f32)>,
    pub blast: Option<Blast>,
    pub free: BlockBonus,
    pub blocking: BlockBonus,
    pub minimum_damage: f32,
    pub idle_regen: f32,
    pub idle_hp: f32,
    pub fragile: Option<Fragile>,
    pub air_aura: Option<(u32, i32, f32)>,
    pub arts_fragile: Option<(u32, f32)>,
    pub air_arts_fragile: f32,
    pub element_aura: Option<(u32, f32, f32)>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Blast {
    pub delay: u32,
    pub power: f32,
    pub duration: u32,
    pub scale: f32,
}

#[derive(Default, Clone, Copy, Debug, Serialize)]
pub(crate) struct BlockBonus {
    pub attack: f32,
    pub defense: f32,
    pub speed: f32,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Fragile {
    LowHp { threshold: f32, scale: f32 },
    Blocked(f32),
    Normal(f32),
}

impl PassiveEffects {
    pub(super) fn include(&mut self, row: Record<'_>) -> bool {
        let mut next = *self;
        if next.read(row).is_none() {
            return false;
        }
        *self = next;
        true
    }

    fn read(&mut self, row: Record<'_>) -> Option<()> {
        if row.nonempty_str("TokenKey").is_some()
            || row.nonempty_str("RangeId").is_some()
            || row.list("ValidModeIndices").is_some_and(|m| !m.is_empty())
        {
            return None;
        }
        let text = row
            .nonempty_str("UpgradeDescription")
            .or_else(|| row.nonempty_str("Description"))?;
        let vars = blackboard(row)?;
        let positive = |key: &str| vars.get(key).copied().filter(|&v| v > 0.);
        let ratio = |key: &str| positive(key).filter(|&v| v <= 1.);
        let duration = |key: &str| frames(positive(key)?).ok().filter(|&v| v > 0);
        let integer = |value: f32| i32::try_from(bounded_integer(value, i32::MAX as u32)?).ok();
        // 脆弱的 damage_scale 已含基础倍率。三个种类分别取最高值。
        let scale = || positive("damage_scale").filter(|&v| v > 1.);
        match (pattern(text).as_str(), vars.len()) {
            ("部署后立即恢复全场友方单位#点生命", 1) => {
                self.heal = integer(positive("value")?)?;
            }
            ("部署后#秒内所有友方【近战位】单位的攻击力和防御力+#%", 3) => {
                let attack = positive("atk")?;
                if positive("def")? != attack {
                    return None;
                }
                self.melee = Some((duration("duration")?, attack, attack));
            }
            (
                "部署经过#秒后，对周围#格内的所有敌人造成相当于攻击力#%的物理伤害，并令其获得#秒#%的脆弱效果，之后自身强制退出战场",
                4,
            ) if text.contains("周围8格内") => {
                self.blast = Some(Blast {
                    delay: duration("interval")?,
                    power: positive("damage_by_atk_scale")?,
                    duration: duration("weak[limit]")?,
                    scale: scale()?,
                });
            }
            ("未阻挡敌人时，攻击力和防御力各+#%", 2) => {
                self.free.attack = positive("atk")?;
                self.free.defense = positive("def")?;
                if self.free.attack != self.free.defense {
                    return None;
                }
            }
            ("未阻挡敌人时攻击力+#%", 1) => self.free.attack = positive("atk")?,
            ("未阻挡敌人时攻击力+#%，阻挡敌人时防御力+#%", 2) => {
                self.free.attack = positive("atk")?;
                self.blocking.defense = positive("def")?;
            }
            ("未阻挡敌人时攻击速度+#，阻挡敌人时攻击力+#%", 2) => {
                self.free.speed = positive("attack_speed")?;
                self.blocking.attack = positive("atk")?;
            }
            ("每次攻击至少造成#%攻击力的伤害", 1) => {
                self.minimum_damage = ratio("atk_scale")?;
            }
            ("技能未开启时，每秒恢复#%的最大生命", 1) => {
                self.idle_regen = ratio("hp_recovery_per_sec_by_max_hp_ratio")?;
            }
            ("技能未开启时，最大生命值提升#%，每秒恢复#%的最大生命", 2) => {
                self.idle_hp = positive("max_hp")?;
                self.idle_regen = ratio("hp_recovery_per_sec_by_max_hp_ratio")?;
            }
            ("攻击范围内的敌人生命少于#%时，令其获得#%的脆弱效果", 2) => {
                self.fragile = Some(Fragile::LowHp {
                    threshold: ratio("hp_ratio")?,
                    scale: scale()?,
                });
            }
            ("攻击范围内被阻挡的敌人获得#%的脆弱效果", 1) => {
                self.fragile = Some(Fragile::Blocked(scale()?));
            }
            ("攻击范围内的非精英和领袖敌人获得#%的脆弱效果", 1) => {
                self.fragile = Some(Fragile::Normal(scale()?));
            }
            (
                "部署后#秒内攻击范围内所有友方远程位单位更不容易被攻击且敌方空中单位获得#%的脆弱效果",
                3,
            ) => {
                let taunt = -integer(-*vars.get("jnight_t.taunt_level")?)?;
                self.air_aura = Some((duration("duration")?, taunt, scale()?));
            }
            ("攻击敌人时对目标施加#%的【法术脆弱】，持续#秒", 2) => {
                self.arts_fragile = Some((duration("weak[magic][limit]")?, scale()?));
            }
            ("攻击范围内的所有空中单位获得#%的【法术脆弱】效果", 1) => {
                self.air_arts_fragile = scale()?;
            }
            (
                "部署后#秒内攻击附带#点凋亡损伤，并使攻击范围内的所有敌人受到#%的【法术脆弱】和【元素脆弱】",
                3,
            ) => {
                self.element_aura = Some((
                    duration("duration")?,
                    positive("attack@dark_damage_value")?,
                    scale()?,
                ));
            }
            _ => return None,
        }
        Some(())
    }
}
