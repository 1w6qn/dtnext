use super::*;

// 技能事件使用逻辑帧，周期天赋保留秒数供 PrecisePeriodicTimer 累计。
#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Drama {
    Arctic {
        blast: Blast,
        shield: Seal,
    },
    Frost {
        blood: Option<i32>,
        burst: IceBurst,
        shield: Seal,
        shield_windup: u32,
        shield_cast: u32,
    },
    Talulah {
        penalty: i32,
        half_def: f32,
        half_res: f32,
        dragon: DragonFire,
        dance: DanceFire,
    },
    Priestess {
        first: f32,
        interval: f32,
        count: u32,
    },
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct IceBurst {
    pub initial: u32,
    pub cooldown: u32,
    pub priority: i32,
    pub windup: u32,
    pub cast: u32,
    pub radius: f32,
    pub scale: f32,
    pub frozen_scale: f32,
    pub cold: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub(crate) struct DragonFire {
    pub initial: u32,
    pub cooldown: u32,
    pub windup: u32,
    pub cast: u32,
    pub radius: f32,
    pub duration: u32,
    pub base_damage: i32,
    pub add_damage: i32,
    pub ramp: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub(crate) struct DanceFire {
    pub initial: u32,
    pub cooldown: u32,
    pub windup: u32,
    pub cast: u32,
    pub radius: f32,
    pub scale: f32,
}

fn positive_int(value: f32) -> Option<i32> {
    (value.fract() == 0. && value > 0. && value < i32::MAX as f32).then_some(value as i32)
}

fn duration(seconds: f32) -> Option<u32> {
    frames(seconds).ok().filter(|&t| t > 0)
}

fn priority(f: &Definition<'_>, skill: &str) -> Option<i32> {
    f.entry("Skills", "PrefabKey", skill)?
        .i64("Priority")?
        .try_into()
        .ok()
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Winter {
    pub normal: Drama,
    pub second: Drama,
    pub invincible: u32,
    pub cold: u32,
}

impl Winter {
    pub(super) fn read(pkg: &Package, f: &Definition<'_>) -> Option<(Self, Revive)> {
        if !faction::verified_release(pkg)
            || f.outer("PrefabKey")?.str("MValue")? != "enemy_1510_frstar2"
        {
            return None;
        }
        let revive = Revive {
            duration: duration(f.talent("reborn.duration")?)?,
            attack: f.talent("reborn.atk")?,
        };
        let winter = Self {
            normal: Drama::frost(f, false, false)?,
            second: Drama::frost(f, true, false)?,
            invincible: duration(f.talent("reborn.reborn_invincible.duration")?)?,
            cold: duration(f.talent("attackfreeze.freeze")?)?,
        };
        (revive.attack >= 0.).then_some((winter, revive))
    }
}

impl Abilities {
    pub(crate) fn cast_profile(&self, revived: bool) -> Option<Drama> {
        if let Some(winter) = self.winter {
            return Some(if revived {
                winter.second
            } else {
                winter.normal
            });
        }
        self.drama.or_else(|| {
            Some(Drama::Arctic {
                blast: self.blast?,
                shield: self.seal?,
            })
        })
    }

    pub(crate) fn ice_ready(&self, t: u32, revived: bool) -> (u32, u32) {
        match self.cast_profile(revived) {
            Some(Drama::Frost { burst, shield, .. }) => (
                t.saturating_add(burst.initial),
                t.saturating_add(shield.initial),
            ),
            Some(Drama::Arctic { blast, shield }) => (
                t.saturating_add(blast.initial),
                t.saturating_add(shield.initial),
            ),
            _ => (u32::MAX, u32::MAX),
        }
    }
}

impl Drama {
    pub(super) fn parse(
        pkg: &Package,
        id: &str,
        f: &Definition<'_>,
        row: Record<'_>,
    ) -> Result<Option<Self>> {
        let (method, motion, life, skills): (_, _, _, &[&str]) = match id {
            "enemy_1510_frstar2_s" => (2, 0, 1, &["IceBurst", "IceShield"]),
            "enemy_3002_ftrtal_s" => (
                1,
                0,
                0,
                &[
                    "DragonFire",
                    "DanceFire",
                    "DragonFire[Half]",
                    "DanceFire[Half]",
                ],
            ),
            "enemy_3009_mpprss" => (0, 1, 0, &[]),
            _ => return Ok(None),
        };
        let options = row.table("Options").context("missing_drama_options")?;
        ensure!(
            faction::verified_release(pkg)
                && options.bool("IsTrainingLevel") == Some(true)
                && options.i64("CharacterLimit").unwrap_or_default() == 0
                && f.outer("PrefabKey").and_then(|v| v.str("MValue")) == Some(id)
                && f.outer_integer("ApplyWay", -1) == method
                && f.outer_integer("Motion", -1) == motion
                && f.outer_integer("LifePointReduce", -1) == life
                && f.outer("NotCountInTotal")
                    .and_then(|v| v.bool("MValue"))
                    .unwrap_or_default()
                    == (id == "enemy_3009_mpprss")
                && f.layers
                    .iter()
                    .flat_map(|r| r.records("Skills"))
                    .all(|r| r.str("PrefabKey").is_some_and(|key| skills.contains(&key))),
            "unsupported_drama_enemy_override"
        );
        let rule = match id {
            "enemy_1510_frstar2_s" => Self::frost(f, false, true),
            "enemy_3002_ftrtal_s" if row.str("OperaConfig") == Some("main_08-15") => {
                Self::talulah(f)
            }
            "enemy_3009_mpprss" => Self::priestess(f),
            _ => None,
        };
        Ok(Some(rule.context("unsupported_drama_enemy_parameters")?))
    }

    fn frost(f: &Definition<'_>, revived: bool, scripted: bool) -> Option<Self> {
        let (burst_key, shield_key) = if revived {
            ("IceBurst[Reborn]", "IceShield[Reborn]")
        } else {
            ("IceBurst", "IceShield")
        };
        let burst = f.cast(burst_key, ["atk_scale", "freeze", "frstar2_s.atk_scale"])?;
        let shield = f.cast(shield_key, ["max_cnt"])?;
        let [scale, cold, frozen_scale] = burst.values;
        let (windup, cast, radius) = if revived || scripted {
            (87, 110, 3.3)
        } else {
            (28, 48, 2.)
        };
        // enm_pfb_18 的 IceBurst/Trigger 是固定半径，blood 的模板逐秒扣除无来源真伤。
        // enm_art_16 中 Skill_3 与 Skill_1 的原速 OnAttack 及动作总长均按 30 FPS 计。
        (scale > 0. && frozen_scale > 0.).then_some(Self::Frost {
            blood: if scripted {
                Some(positive_int(f.talent("blood.damage")?)?)
            } else {
                None
            },
            burst: IceBurst {
                initial: burst.initial,
                cooldown: burst.cooldown,
                priority: priority(f, burst_key)?,
                windup,
                cast,
                radius,
                scale,
                frozen_scale,
                cold: duration(cold)?,
            },
            shield: Seal {
                initial: shield.initial,
                cooldown: shield.cooldown,
                priority: priority(f, shield_key)?,
                max_count: positive_int(shield.values[0])? as u32,
            },
            shield_windup: 55,
            shield_cast: 90,
        })
    }

    fn talulah(f: &Definition<'_>) -> Option<Self> {
        // enm_pfb_20 的两种模式都由 Skill_01、Skill_02 绑定 enm_art_19 的 Skill_1、Skill_2。
        let dragon = |skill| {
            let c = f.cast(
                skill,
                [
                    "dragon_fire.duration",
                    "dragon_fire.baseDamage",
                    "dragon_fire.addOnDamage",
                    "dragon_fire.addOnDuration",
                    "range_radius",
                ],
            )?;
            let [life, base, bonus, ramp, radius] = c.values;
            (radius > 0. && ramp <= life).then_some(DragonFire {
                initial: c.initial,
                cooldown: c.cooldown,
                windup: 30,
                cast: 60,
                radius,
                duration: duration(life)?,
                base_damage: positive_int(base)?,
                add_damage: positive_int(bonus)?,
                ramp: duration(ramp)?,
            })
        };
        let dance = |skill| {
            let c = f.cast(skill, ["atk_scale", "range_radius"])?;
            let [scale, radius] = c.values;
            (scale > 0. && radius > 0.).then_some(DanceFire {
                initial: c.initial,
                cooldown: c.cooldown,
                windup: 77,
                cast: 110,
                radius,
                scale,
            })
        };
        // enm_pfb_20 的 HalfHp 只切换一次。两套模式只有参数完全相同才能共用。
        let fire = dragon("DragonFire")?;
        let slash = dance("DanceFire")?;
        let half_def = f.talent("halfhp.def")?;
        let half_res = f.talent("halfhp.magic_resistance")?;
        (fire == dragon("DragonFire[Half]")?
            && slash == dance("DanceFire[Half]")?
            && half_def >= 0.
            && half_res >= 0.)
            .then_some(Self::Talulah {
                penalty: positive_int(-f.talent("dead.value")?)?,
                half_def,
                half_res,
                dragon: fire,
                dance: slash,
            })
    }

    fn priestess(f: &Definition<'_>) -> Option<Self> {
        let first = f.talent("Effect.first_trigger_interval")?;
        let interval = f.talent("Effect.interval")?;
        // enm_pfb_20 的 enemy_mpprss_effect_scale 只有两次特效变化，无终局指令。
        (first > 0. && interval > 0.).then_some(Self::Priestess {
            first,
            interval,
            count: 2,
        })
    }
}
