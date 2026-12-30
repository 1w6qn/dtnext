use super::{Definition, faction, frames};
use anyhow::{Context, Result, ensure};
use dtnext_data::{Package, Record};
use serde::Serialize;
use std::collections::BTreeSet;

mod reunion;
pub(crate) use reunion::{Capture, Shield, Show};

const QUEEN: &str = "enemy_3006_tersia";
const AMY: &str = "enemy_1552_mmamiy";
const ASSASSIN: &str = "enemy_1419_mmcike";

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    Queen {
        first: Orbit,
        second: Orbit,
        meet_initial: u32,
        meet_cooldown: u32,
        meet_radius: f32,
        check_interval: f32,
        meet_cast: u32,
        switch_delay: f32,
        knock_back: i32,
        push_force: [f32; 2],
        move_multiplier: f32,
    },
    Amy {
        effect_initial: u32,
        effect_cooldown: u32,
        bleed_interval: f32,
        bleed_hp_ratio: f32,
        check_radius: f32,
    },
    Assassin {
        blink: Option<Blink>,
        release_radius: f32,
    },
    Lramiy {
        capture: Capture,
    },
    Lrssia {
        revive_duration: u32,
        show: Show,
    },
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Orbit {
    pub count: u8,
    pub initial_radius: f32,
    pub radius: f32,
    pub angular_speed: f32,
    pub hit_radius: f32,
    pub hit_cooldown: f32,
    pub scale: f32,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Blink {
    pub initial: u32,
    pub cooldown: u32,
    pub hp_ratio: f32,
    pub distance: f32,
    pub block_free: f32,
}

fn timing(f: &Definition<'_>, name: &str) -> Option<(u32, u32)> {
    let s = f.entry("Skills", "PrefabKey", name)?;
    (s.i64("SpCost")? == 0 && s.table_list_or_empty("Blackboard")?.is_empty()).then_some((
        frames(s.f32("InitCooldown")?).ok()?,
        frames(s.f32("Cooldown")?).ok()?,
    ))
}

fn push_force(pkg: &Package, level: i32) -> Option<[f32; 2]> {
    let data = pkg.root("gamedata_const")?;
    let forces = data.list("PushForces")?;
    let max = i64::try_from(forces.len().checked_sub(1)?).ok()?;
    let zero = data.i64("PushForceZeroIndex")?;
    // 两种裹骸死士的关内覆盖均为重量 0。非正面或相距至多 0.25 格时减两级。
    let force = |delta: i64| {
        let index = (zero + i64::from(level) + delta).clamp(0, max) as usize;
        forces.f32(index).filter(|v| v.is_finite() && *v >= 0.)
    };
    Some([force(0)?, force(-2)?])
}

impl Role {
    pub(super) fn bind_gaps(&self, gaps: &mut BTreeSet<String>) {
        let (skills, talents): (&[&str], &[&str]) = match self {
            Self::Queen { .. } => (
                &["MeetAmy"],
                &[
                    "DevilSystem.attack@atk_scale",
                    "DevilSystem.attack@s2_atk_scale",
                    "DevilSystem.attack@kock_back",
                    "DevilSystem.enemy_key",
                ],
            ),
            Self::Amy { .. } => (
                &["AmyEffect"],
                &["Bleeding.interval", "Bleeding.hp_ratio", "ChoseMode.mode"],
            ),
            Self::Assassin { .. } => return,
            Self::Lramiy { .. } => (&["Heal", "CaptureLrssia"], &[]),
            Self::Lrssia { .. } => {
                for index in 1..=5 {
                    let suffixes: &[&str] = if index == 5 {
                        &["times"]
                    } else {
                        &[
                            "projectile_count_each_trigger",
                            "cooldown",
                            "projectile_life_time",
                        ]
                    };
                    for suffix in [
                        "radius",
                        "dynamic_spd",
                        "force",
                        "move_speed",
                        "move_speed_duration",
                    ]
                    .into_iter()
                    .chain(suffixes.iter().copied())
                    {
                        gaps.remove(&format!(
                            "talent_not_simulated:ProjectileShieldP1_{index}.{suffix}"
                        ));
                    }
                }
                (
                    &["switch2s1", "summonShield", "summonShield_2"],
                    &[
                        "Animation.revive_duration_p1",
                        "AOE.value",
                        "AOE.force",
                        "AOE.move_speed",
                        "AOE.move_speed_duration",
                        "RebornP2.revive_duration_p2",
                        "Reborn.duration",
                    ],
                )
            }
        };
        for skill in skills {
            gaps.remove(&format!("skill_not_simulated:{skill}"));
        }
        for talent in talents {
            gaps.remove(&format!("talent_not_simulated:{talent}"));
        }
    }

    pub(super) fn parse(
        pkg: &Package,
        id: &str,
        f: &Definition<'_>,
        row: Record<'_>,
    ) -> Result<Option<Self>> {
        if matches!(id, reunion::ACTOR | reunion::PARTNER) {
            return reunion::parse(pkg, id, f, row);
        }
        if !matches!(id, QUEEN | AMY | ASSASSIN | "enemy_1419_mmcike_b")
            || !row
                .records("EnemyDbRefs")
                .any(|r| r.str("Id") == Some(QUEEN))
        {
            return Ok(None);
        }
        let prefab = if id == "enemy_1419_mmcike_b" {
            ASSASSIN
        } else {
            id
        };
        let opts = row.table("Options").context("missing_tersia_options")?;
        ensure!(
            faction::verified_release(pkg)
                && opts.bool("IsTrainingLevel") == Some(true)
                && opts.bool("IsPredefinedCardsSelectable") == Some(false)
                && row.records("EnemyDbRefs").any(|r| r.str("Id") == Some(AMY))
                && f.outer("PrefabKey").and_then(|v| v.str("MValue")) == Some(prefab)
                && f.outer_integer("ApplyWay", -1) == 0
                && f.outer_integer("Motion", -1) == 0
                && f.outer("NotCountInTotal")
                    .and_then(|v| v.bool("MValue"))
                    .unwrap_or_default()
                    == (prefab != ASSASSIN),
            "unsupported_tersia_scenario"
        );
        let expected_life = match prefab {
            QUEEN => 0,
            AMY => 3,
            _ => 1,
        };
        ensure!(
            f.outer_integer("LifePointReduce", -1) == expected_life,
            "unsupported_tersia_exit"
        );
        let role = match prefab {
            QUEEN => Self::queen(pkg, f, opts),
            AMY => Self::amy(f),
            _ => Self::assassin(f, id == ASSASSIN),
        };
        Ok(Some(role.context("unsupported_tersia_parameters")?))
    }

    fn queen(pkg: &Package, f: &Definition<'_>, opts: Record<'_>) -> Option<Self> {
        let target = f.entry("TalentBlackboard", "Key", "DevilSystem.enemy_key")?;
        let first = f.talent("DevilSystem.attack@atk_scale")?;
        let second = f.talent("DevilSystem.attack@s2_atk_scale")?;
        let force = f.talent("DevilSystem.attack@kock_back")?;
        let (meet_initial, meet_cooldown) = timing(f, "MeetAmy")?;
        if target.str("ValueStr")? != AMY || first <= 0. || second <= 0. || force.fract() != 0. {
            return None;
        }
        // enm_pfb_20 的 AroundTargetRangedAttack 只定生成位置。
        // [uc]projectiles 的 RotateAroundMovement 每帧归一化方向，再应用自身半径。
        Some(Self::Queen {
            first: Orbit {
                count: 3,
                initial_radius: 0.8,
                radius: 0.8,
                angular_speed: 120.,
                hit_radius: 0.6,
                hit_cooldown: 10.,
                scale: first,
            },
            second: Orbit {
                count: 6,
                initial_radius: 13.,
                radius: 1.3,
                angular_speed: 100.,
                hit_radius: 0.8,
                hit_cooldown: 20.,
                scale: second,
            },
            meet_initial,
            meet_cooldown,
            meet_radius: 1.,
            check_interval: 0.1,
            // enm_art_19 的 Skill 轨长 237 帧，无 OnAttack。切换由施放期 buff 结束驱动。
            meet_cast: 237,
            switch_delay: 0.2,
            knock_back: force as i32,
            push_force: push_force(pkg, force as i32)?,
            move_multiplier: opts
                .f32("MoveMultiplier")
                .filter(|v| v.is_finite() && *v > 0.)?,
        })
    }

    fn amy(f: &Definition<'_>) -> Option<Self> {
        let (effect_initial, effect_cooldown) = timing(f, "AmyEffect")?;
        let bleed_interval = f.talent("Bleeding.interval")?;
        let bleed_hp_ratio = f.talent("Bleeding.hp_ratio")?;
        // 另一个关卡使用同一预制体的召唤和复生。这里只接受未启用周期掉血与召唤的配置。
        if bleed_interval != -1.
            || bleed_hp_ratio != -1.
            || f.talent("ChoseMode.mode")? != 0.
            || !["SummonAmblls", "DevilParticel", "TriggerDevilParticel"]
                .iter()
                .all(|skill| {
                    f.entry("Skills", "PrefabKey", skill)
                        .and_then(|s| s.f32("InitCooldown"))
                        == Some(9999.)
                })
        {
            return None;
        }
        Some(Self::Amy {
            effect_initial,
            effect_cooldown,
            bleed_interval,
            bleed_hp_ratio,
            check_radius: 1.,
        })
    }

    fn assassin(f: &Definition<'_>, database: bool) -> Option<Self> {
        if f.int("MassLevel", -1) != 0 {
            return None;
        }
        let blink = if database {
            let c = f.entry("Skills", "PrefabKey", "Blink")?;
            if c.f32("Cooldown")? != 99999. || c.i64("SpCost")? != 0 {
                return None;
            }
            let arg = |name: &str| {
                c.records("Blackboard")
                    .find(|x| x.str("Key") == Some(name))?
                    .f32("Value")
                    .filter(|v| v.is_finite() && *v > 0.)
            };
            Some(Blink {
                initial: frames(c.f32("InitCooldown")?).ok()?,
                cooldown: 99999 * super::FPS,
                hp_ratio: arg("max_hp_ratio")?,
                distance: arg("dist")?,
                block_free: 0.2,
            })
        } else {
            if f.layers
                .iter()
                .any(|r| r.records("Skills").next().is_some())
            {
                return None;
            }
            None
        };
        Some(Self::Assassin {
            blink,
            release_radius: 10.,
        })
    }
}
