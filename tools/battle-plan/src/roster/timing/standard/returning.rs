use super::{Arc, Fields, Profile, Projectile, Projectiles, Scene, one, simple};
use crate::roster::timing::{Clips, PlaybackRule, Returning, attack};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq)]
pub(in crate::roster::timing) struct Missile {
    flight: Projectile,
    spec: Returning,
    inverse: bool,
}

#[derive(Default)]
pub(in crate::roster::timing) struct Skills {
    strike: Option<(usize, Missile, PlaybackRule)>,
    pair: Option<(usize, usize)>,
}

fn off(fields: &Fields<'_>, keys: &[&str]) -> bool {
    keys.iter().all(|key| fields.field(key) == Some(&[0]))
}

// 普通弹体命中即销毁。回旋弹体只允许命中一次，达到上限后仍需存活至返还。
pub(super) fn missile(parts: &[&Fields<'_>]) -> Option<Missile> {
    let motion = one(parts.iter().filter(|m| m.field("_speed").is_some()))?;
    if motion.field("_comeBack") != Some(&[1])
        || motion.field("_updateDelayTimeOnlyOnce") != Some(&[1])
        || motion.field("_forceReachedWhenTimeup") != Some(&[1])
        || motion.number("_onlyReachedInTime") != Some(0.)
        || !off(
            motion,
            &[
                "_useSourceDirection",
                "_useTargetDirection",
                "_useStartToTarget",
                "_flyToTargetLocationOnly",
                "_flyToPredefinedLocation",
                "_fixOnProjectileReached",
            ],
        )
    {
        return None;
    }
    let target = one(parts
        .iter()
        .filter(|m| m.field("_alwaysHitTraceTargetInTheEnd").is_some()))?;
    if target.field("_alwaysHitTraceTargetInTheEnd") != Some(&[1])
        || target.field("_fireProjectileReachedEvent") != Some(&[1])
        || target.field("_hitNumType") != Some(&[1])
        || target.field("_maxHitNum") != Some(&1_i32.to_le_bytes())
        || target.field("_lifeTimeType") != Some(&[1])
        || target.number("_randomDelayToBorn") != Some(0.)
        || target.text("_randomDelayToBornKey") != Some("")
        || !off(
            target,
            &[
                "_alwaysHitTraceTargetWhenReached",
                "_stopAfterMaxHit",
                "_stopAfterFirstHit",
                "_canHitSameTargetMultipleTimes",
                "_stopWhenSourceInvalid",
                "_getMaxHitNumFromBB",
                "_getLifeTimeFromBB",
            ],
        )
    {
        return None;
    }
    let (delay, arc, inverse) = if motion.field("_moveType").is_some() {
        if motion.field("_moveType") != Some(&1_i32.to_le_bytes())
            || motion.field("_clearTraceTargetWhenReached") != Some(&[1])
            || !off(motion, &["_useDynamicSpeed", "_addInertia"])
            || motion.text("_speedKey") != Some("")
            || motion.field("_randomOffset") != Some(&[0; 12])
            || [
                "_deltaSpeedPerSec",
                "_delayToStart",
                "_delayToReachAfterHit",
            ]
            .iter()
            .any(|k| motion.number(k) != Some(0.))
        {
            return None;
        }
        (motion.number("_delayAfterReached")?, None, false)
    } else {
        if motion.field("_delayAfterReached") != Some(&[1])
            || !off(motion, &["_useRandomHeight", "_randomInverseParacurve"])
            || motion.field("_randomHeightRange") != Some(&[0; 8])
        {
            return None;
        }
        let arc = Arc::new(
            motion.number("_raiseHeight")?,
            motion.number("_noRaiseHeightThreshold")?,
        )?;
        let inverse = match motion.field("_inverseParacurve")? {
            [0] => false,
            [1] => true,
            _ => return None,
        };
        (motion.number("_delayTime")?, Some(arc), inverse)
    };
    let speed = motion.number("_speed").filter(|&n| n > 0.)?;
    let speed_scale = motion.number("_comeBackSpeedScale").filter(|&n| n > 0.)?;
    let life_time = target.number("_lifeTime")?;
    if !crate::stage::frames(life_time).is_ok_and(|n| n > 0)
        || !(0. ..life_time).contains(&delay)
        || !(speed * speed_scale).is_finite()
        || speed * speed_scale <= 0.
    {
        return None;
    }
    Some(Missile {
        flight: Projectile { speed, arc },
        spec: Returning {
            speed_scale,
            delay,
            life_time,
            strike_slot: None,
            additional_delay: None,
        },
        inverse,
    })
}

fn direct(action: &Fields<'_>) -> bool {
    action.enabled()
        && action.field("_attackType") == Some(&1_i32.to_le_bytes())
        && action.field("_damageType") == Some(&1_i32.to_le_bytes())
        && action.field("_projectileDestination") == Some(&[0; 4])
        && action.field("_fireCreateProjectileEvent") == Some(&[1])
        && action.field("_useMountGroup") == Some(&[0])
        && action.field("_extraProjectileKeys") == Some(&[0; 4])
        && action.text("_upAnimKey") == Some("")
        && action.number("_atkScale") == Some(1.)
        && action.text("_atkScaleKey") == Some("atk_scale")
}

fn default_shot(action: &Fields<'_>) -> bool {
    simple(action)
        && direct(action)
        && action.text("_animKey") == Some("Attack")
        && action.text("_downAnimKey") == Some("Attack_Down")
}

impl Projectiles {
    pub(super) fn bind_returning_slot(
        &mut self,
        id: &str,
        slot: usize,
        mode: &Fields<'_>,
        action: Option<&Fields<'_>>,
    ) {
        let skills = self.returning_skills.entry(id.to_owned()).or_default();
        if mode.field("_attackBlackboardModeIndex") == Some(&(-1_i32).to_le_bytes())
            && mode.field("_recoverSpIfTargetDead") == Some(&[1])
            && let Some(atk) = action.filter(|a| default_shot(a))
            && let Some(shot) = atk
                .text("_projectileKey")
                .and_then(|s| self.returning.get(s))
            && let Some(playback) = PlaybackRule::read(atk)
        {
            skills.strike = Some((slot, *shot, playback));
        }
        if mode.field("_playSkillBeginAnim") == Some(&[1])
            && mode.text("_beginAnim") == Some("Skill_Begin")
            && mode.text("_beginAnimDown") == Some("Skill_Down_Begin")
            && let Some(value) = mode
                .field("_attackBlackboardModeIndex")
                .and_then(|v| Some(i32::from_le_bytes(v.try_into().ok()?)))
                .filter(|&n| n > 0)
        {
            skills.pair = Some((slot, value as usize));
        }
    }
}

pub(super) fn mode_action<'a>(
    scene: &'a Scene<'_>,
    modes: &[u8],
    index: usize,
) -> Option<&'a Fields<'a>> {
    let offset = 4 + index.checked_mul(12)?;
    if modes.get(offset..offset + 4)? != [0; 4] {
        return None;
    }
    let id = i64::from_le_bytes(modes.get(offset + 4..offset + 12)?.try_into().ok()?);
    let mode = scene.components.get(&id)?;
    let action = scene.components.get(&mode.reference("_attack")?)?;
    let body = scene.parent(action.reference("m_GameObject")?)?;
    (mode.enabled()
        && scene.name(body) == Some("Body")
        && scene.parent(body) == mode.reference("m_GameObject"))
    .then_some(action)
}

pub(super) fn bind(
    projectiles: &Projectiles,
    id: &str,
    file: &[u8],
    names: &BTreeMap<&str, &str>,
    views: &[Clips<'_>],
    base: Missile,
    profile: &mut Profile,
) -> Option<usize> {
    let scene = Scene::parse(
        file,
        &[
            "_modes",
            "_skinKey",
            "_attack",
            "_projectileKey",
            "fromAnimKey",
        ],
    )?;
    let root = one(scene.components.values().filter(|m| {
        m.enabled()
            && m.field("_traitAbility").is_some()
            && m.reference("m_GameObject").and_then(|g| scene.name(g)) == Some(id)
    }))?;
    let trait_data = scene.components.get(&root.reference("_traitAbility")?)?;
    let modes = root.field("_modes")?;
    let normal = mode_action(&scene, modes, 0)?;
    if !trait_data.enabled()
        || trait_data.text("_skinKey") != Some("Bullet")
        || !default_shot(normal)
        || base.flight.arc.is_some()
        || !std::ptr::eq(normal, super::primary(&scene, id, Some("loopshooter"))?)
    {
        return None;
    }
    profile.returning = Some(base.spec);
    profile.projectile_speed = Some(base.flight.speed);
    let skills = projectiles.returning_skills.get(id)?;
    let spec = profile.returning.as_mut()?;
    if let Some((slot, strike, rule)) = skills.strike
        && strike == base
        && PlaybackRule::read(normal) == Some(rule)
    {
        spec.strike_slot = Some(slot);
    }
    let (slot, index) = skills.pair?;
    let pair = |i| {
        let action = mode_action(&scene, modes, i)?;
        if !direct(action)
            || action.field("_waitForAttackEvent") != Some(&[1])
            || action.number("_preDelay") != Some(0.)
            || action.field("_timeMode") != Some(&[0; 4])
            || action.field("_additionalTimes") != Some(&1_i32.to_le_bytes())
            || action.field("_emitToInputPosWhenTargetIsInvalid") != Some(&[1])
            || action.text("_animKey") != Some("Skill_Loop")
            || action.text("_downAnimKey") != Some("Skill_Down_Loop")
        {
            return None;
        }
        let first = *projectiles.returning.get(action.text("_projectileKey")?)?;
        let second = *projectiles
            .returning
            .get(action.text("_additionalProjectile")?)?;
        let delay = action.number("_triggerDelta")?;
        if first.spec != base.spec
            || first.flight.arc.is_none()
            || first.inverse
            || !second.inverse
            || first.flight != second.flight
            || first.spec != second.spec
            || delay <= 0.
            || delay >= base.spec.life_time
        {
            return None;
        }
        Some((first.flight, delay, PlaybackRule::read(action)?))
    };
    let (flight, delay, rule) = pair(index)?;
    if pair(index + 1)? != (flight, delay, rule) {
        return None;
    }
    let keys = [*names.get("Skill_Loop")?, *names.get("Skill_Down_Loop")?];
    let time = attack(views, &keys)?;
    let playback = rule.bind(views, &keys)?;
    profile.skill_attack = Some(time);
    profile.skill_playback = Some(playback);
    profile.skill_projectile_speed = Some(flight.speed);
    profile.skill_projectile_arc = flight.arc;
    spec.additional_delay = Some(delay);
    Some(slot)
}
