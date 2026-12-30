use super::*;

pub(super) const ACTOR: &str = "enemy_3008_lramiy";
pub(super) const PARTNER: &str = "enemy_3007_lrssia";

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Capture {
    pub heal_initial: u32,
    pub heal_cooldown: u32,
    pub heal_windup: u32,
    pub heal_cast: u32,
    pub radius: f32,
    pub damage: i32,
    pub interval: f32,
    pub duration: u32,
    pub win_delay: u32,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Shield {
    pub orbit: Orbit,
    pub start: u32,
    pub lifetime: u32,
    pub slow: f32,
    pub slow_duration: u32,
    pub impulse: f32,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Show {
    pub switch_initial: u32,
    pub switch_cast: u32,
    pub transition: u32,
    pub burst_damage: i32,
    pub burst_speed: f32,
    pub burst_slow_duration: u32,
    pub burst_impulse: f32,
    pub first_initial: u32,
    pub first_windup: u32,
    pub shields: [Shield; 4],
    pub cancel_initial: u32,
    pub second_initial: u32,
    pub second_windup: u32,
    pub salvo: Shield,
    pub salvo_count: u8,
    pub salvo_interval: f32,
    pub salvo_orbit: u32,
    pub salvo_speed: f32,
}

fn number(x: f32) -> Option<i32> {
    (x.fract() == 0. && x >= 0. && x < i32::MAX as f32).then_some(x as i32)
}

fn capture(f: &Definition<'_>) -> Option<Capture> {
    let (heal_initial, heal_cooldown) = timing(f, "Heal")?;
    let cast = f.entry("Skills", "PrefabKey", "CaptureLrssia")?;
    if cast.i64("SpCost")? != 0
        || cast.f32("InitCooldown")? != 0.
        || cast.f32("Cooldown")? != 0.
        || cast.list("Blackboard")?.len() != 3
    {
        return None;
    }
    let arg = |key: &str| {
        cast.records("Blackboard")
            .find(|r| r.str("Key") == Some(key))?
            .f32("Value")
            .filter(|v| v.is_finite() && *v > 0.)
    };
    Some(Capture {
        heal_initial,
        heal_cooldown,
        // enm_art_19 / Attack。CaptureLrssia 独立按 enm_pfb_20 的固定施放时长。
        heal_windup: 21,
        heal_cast: 48,
        radius: arg("range_radius")?,
        damage: number(arg("value")?)?,
        interval: 1.,
        duration: frames(13.).ok()?,
        win_delay: frames(arg("win")?).ok()?,
    })
}

fn show(pkg: &Package, f: &Definition<'_>, opts: Record<'_>) -> Option<Role> {
    let (switch_initial, _) = timing(f, "switch2s1")?;
    let (first_initial, _) = timing(f, "summonShield")?;
    let (cancel_initial, _) = timing(f, "cancelShield")?;
    let second = f.cast("summonShield_2", ["max_time"])?;
    let revive_duration = frames(f.talent("Reborn.duration")?).ok()?;
    if revive_duration != frames(f.talent("RebornP2.revive_duration_p2")?).ok()? {
        return None;
    }
    let multiplier = opts
        .f32("MoveMultiplier")
        .filter(|v| v.is_finite() && *v > 0.)?;
    // 本演出唯一可受击退的移动目标为重量 5 的 3008。这里的击退不使用朝向修正。
    let impulse = |value: f32| Some(push_force(pkg, number(value)? - 5)?[0] * 0.02 * multiplier);
    let shield = |index: u8| -> Option<Shield> {
        let value = |suffix: &str| f.talent(&format!("ProjectileShieldP1_{index}.{suffix}"));
        let radius = value("radius")?;
        let salvo = index == 5;
        let count = if salvo {
            1
        } else {
            u8::try_from(number(value("projectile_count_each_trigger")?)?).ok()?
        };
        let slow = value("move_speed")?;
        if !(1..=8).contains(&count) || radius <= 0. || !(-1.0..=0.0).contains(&slow) {
            return None;
        }
        let (hit_cooldown, lifetime) = if salvo {
            (0., 0)
        } else {
            let lifetime = value("projectile_life_time")?;
            let cooldown = value("cooldown")?;
            if lifetime <= 0. || cooldown <= lifetime {
                return None;
            }
            (cooldown, frames(lifetime).ok()?)
        };
        Some(Shield {
            orbit: Orbit {
                count,
                initial_radius: radius,
                radius,
                angular_speed: value("dynamic_spd")?
                    * if index.is_multiple_of(2) { -1. } else { 1. },
                hit_radius: if salvo { 0.1 } else { 0.2 },
                hit_cooldown,
                scale: 1.,
            },
            start: if salvo { 0 } else { u32::from(index - 1) * 9 },
            lifetime,
            slow,
            slow_duration: frames(value("move_speed_duration")?).ok()?,
            impulse: impulse(value("force")?)?,
        })
    };
    let action = Show {
        switch_initial,
        switch_cast: frames(1.33).ok()?,
        transition: frames(f.talent("Animation.revive_duration_p1")? + 0.1).ok()?,
        burst_damage: number(f.talent("AOE.value")?)?,
        burst_speed: f.talent("AOE.move_speed")?,
        burst_slow_duration: frames(f.talent("AOE.move_speed_duration")?).ok()?,
        burst_impulse: impulse(f.talent("AOE.force")?)?,
        first_initial,
        // C2_Skill_1 的 OnAttack 在动画第 26 帧。
        first_windup: 26,
        shields: [shield(1)?, shield(2)?, shield(3)?, shield(4)?],
        cancel_initial,
        second_initial: second.initial,
        second_windup: frames(1.).ok()?,
        salvo: shield(5)?,
        salvo_count: number(second.values[0])?.try_into().ok()?,
        salvo_interval: 0.6,
        // MovementSwitchControllerBasedOnTime 先取 times，随后 SelectAmiy 切到定速跟踪。
        salvo_orbit: frames(f.talent("ProjectileShieldP1_5.times")?).ok()?,
        salvo_speed: 1.6,
    };
    Some(Role::Lrssia {
        revive_duration,
        show: action,
    })
}

pub(super) fn parse(
    pkg: &Package,
    id: &str,
    f: &Definition<'_>,
    row: Record<'_>,
) -> Result<Option<Role>> {
    let opts = row.table("Options").context("missing_reunion_options")?;
    let actor = id == ACTOR;
    ensure!(
        faction::verified_release(pkg)
            && opts.bool("IsTrainingLevel") == Some(true)
            && opts.bool("IsPredefinedCardsSelectable") == Some(false)
            && [ACTOR, PARTNER, "enemy_1432_lrccon_2"]
                .into_iter()
                .all(|name| row
                    .records("EnemyDbRefs")
                    .any(|r| r.str("Id") == Some(name)))
            && f.outer("PrefabKey").and_then(|v| v.str("MValue")) == Some(id)
            && f.outer_integer("ApplyWay", -1) == 0
            && f.outer_integer("Motion", -1) == i64::from(actor)
            && f.outer_integer("LifePointReduce", -1) == 0
            && f.outer("NotCountInTotal")
                .and_then(|v| v.bool("MValue"))
                .unwrap_or_default()
                == actor
            && (!actor || f.int("MassLevel", -1) == 5),
        "unsupported_reunion_scenario"
    );
    let role = if actor {
        Role::Lramiy {
            capture: capture(f).context("unsupported_capture_parameters")?,
        }
    } else {
        show(pkg, f, opts).context("unsupported_lrssia_parameters")?
    };
    Ok(Some(role))
}
