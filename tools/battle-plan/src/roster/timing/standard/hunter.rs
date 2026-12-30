use super::super::{Binding, HunterMotion, HunterSkill, Playback, PlaybackRule, attack, once};
use super::{
    Fields, Profile, Projectile, Projectiles, Scene, common, events::Clips, one, opener::Segments,
    returning::mode_action, simple,
};
use std::collections::BTreeMap;

// 两种射击都要求尚有弹药。补弹只在部分或全部耗尽时可用，状态集合的顺序不固定。
fn trigger(fields: &Fields<'_>, reload: bool, flag: Option<i32>) -> Option<()> {
    let types = fields.field("_triggerValidType")?;
    let pair = |a: i32, b: i32| types[4..8] == a.to_le_bytes() && types[8..] == b.to_le_bytes();
    (fields.enabled()
        && types.len() == 12
        && types[..4] == 2_i32.to_le_bytes()
        && if reload {
            pair(1, 2) || pair(2, 1)
        } else {
            pair(0, 1) || pair(1, 0)
        }
        && fields.field("_checkReloadFlag") == Some(&[u8::from(flag.is_some())])
        && fields.field("_reloadFlag") == Some(&flag.unwrap_or(0).to_le_bytes()))
    .then_some(())
}

fn counter(fields: &Fields<'_>, reload: bool) -> Option<()> {
    let key = fields.text("templateKey")?;
    (fields.enabled()
        && fields.field("_startEvent") == Some(&5_i32.to_le_bytes())
        && fields.field("_endEvent") == Some(&3_i32.to_le_bytes())
        && fields.field("_forceFinishBuffOnCastEnd") == Some(&[0])
        && fields.text("key") == Some("dynamic")
        && fields.number("value")
            == Some(match (key, reload) {
                ("coldst_tr_add" | "ray_tr_add" | "snhunt_tr_add", true) => 1.,
                ("coldst_tr_sub" | "ray_tr_sub", false) => -1.,
                ("snhunt_tr_sub", false) => 1.,
                _ => return None,
            }))
    .then_some(())
}

pub(super) fn skill(
    projectiles: &Projectiles,
    scene: &Scene<'_>,
    root: i64,
    mode: &Fields<'_>,
) -> Option<HunterSkill> {
    if let Some(buff) = scene.root_component(root, "_passiveBuffs") {
        if buff.field("_passiveBuffs") != Some(&[0; 4]) || buff.number("_preDelay") != Some(0.) {
            return None;
        }
        let templates = buff.values("templateKey");
        if templates == [b"coldst_s_2[reload]".as_slice(), b"switch_mode_restart_fsm"]
            && buff.text("key") == Some("mode")
            && buff.field("_waitForCasting") == Some(&[1])
            && buff.values("value").last().copied() == Some(1_f32.to_le_bytes().as_slice())
            && mode.field("_playSkillBeginAnim") == Some(&[0])
            && mode.field("_defaultModeIndex") == Some(&[0; 4])
        {
            return Some(HunterSkill::SlowReload);
        }
        if templates
            == [
                b"ray_s_3[reload]".as_slice(),
                b"ray_s_3[mode]",
                b"ray_s_3[sp]",
            ]
            && mode.field("_attackBlackboardModeIndex") == Some(&4_i32.to_le_bytes())
            && mode.field("_rangeIdModeIndex") == Some(&4_i32.to_le_bytes())
            && mode.field("_playSkillBeginAnim") == Some(&[1])
            && mode.text("_beginAnim") == Some("Skill_3_Begin")
            && mode.text("_beginAnimDown") == Some("Skill_Down_3_Begin")
        {
            return Some(HunterSkill::FillFirst);
        }
        return None;
    }
    let action = scene.root_component(root, "_projectileKey")?;
    let check = scene.components.get(&mode.reference("_trigger")?)?;
    trigger(check, false, None)?;
    counter(scene.root_component(root, "_startEvent")?, false)?;
    if mode.field("_defaultModeIndex") != Some(&(-1_i32).to_le_bytes())
        || mode.field("_attackBlackboardModeIndex") != Some(&(-1_i32).to_le_bytes())
        || !simple(action)
        || action.text("_animKey") != Some("Skill_1")
        || action.text("_downAnimKey") != Some("Skill_Down_1")
        || action.text("_upAnimKey") != Some("")
    {
        return None;
    }
    let shot = *projectiles.ordinary.get(action.text("_projectileKey")?)?;
    Some(HunterSkill::Strike(shot, PlaybackRule::read(action)?))
}

#[derive(Clone, Copy, PartialEq)]
struct Cycle {
    projectile: Projectile,
    event: f32,
    playback: Playback,
    motion: HunterMotion,
}

// 组合攻击按 _abilityConfigs 关联三个子动作，_triggers 数组顺序与它并不总是一致。
fn cycle(
    scene: &Scene<'_>,
    controllers: &Scene<'_>,
    group: &Fields<'_>,
    names: &BTreeMap<&str, &str>,
    views: &[Clips<'_>],
    projectiles: &Projectiles,
) -> Option<Cycle> {
    if group.field("_firstAttackIfAbilityChanged") != Some(&[1])
        || group.field("_resetSubAbilityCooldown") != Some(&[1])
        || group.field("_updateCooldownBySubAbilityCooldownDuringCasting") != Some(&[1])
        || group.field("_selectAbilitySequentially") != Some(&[0])
        || group.values("_ability").len() != 3
        || group.values("_trigger").len() != 3
        || [
            "_alwaysUseTrigger",
            "_useInputTarget",
            "_checkInputTargetInTrigger",
        ]
        .iter()
        .any(|field| {
            let flags = group.values(field);
            flags.len() != 3 || flags.iter().any(|&v| v != [0])
        })
    {
        return None;
    }
    let parent = group.reference("m_GameObject")?;
    let mode = scene.parent(scene.parent(parent)?)?;
    let motion = |index: usize, name: &str, flag: Option<i32>| {
        let reload = flag.is_none();
        let action = scene
            .components
            .get(&Fields::local_id(group.values("_ability")[index])?)?;
        let check = controllers
            .components
            .get(&Fields::local_id(group.values("_trigger")[index])?)?;
        let object = action.reference("m_GameObject")?;
        if !action.enabled()
            || scene.name(object) != Some(name)
            || scene.parent(object) != Some(parent)
            || scene.parent(check.reference("m_GameObject")?) != Some(object)
            || action.field("_allowNoTarget") != Some(&[u8::from(reload)])
            || action.field("_affectedBySlowDown") != Some(&[0])
        {
            return None;
        }
        trigger(check, reload, flag)?;
        counter(
            one(controllers.components.values().filter(|c| {
                c.reference("m_GameObject") == Some(object)
                    && c.field("_forceFinishBuffOnCastEnd").is_some()
            }))?,
            reload,
        )?;
        if index == 0 && simple(action) && action.text("_upAnimKey") == Some("") {
            let mut keys = vec![*names.get(action.text("_animKey")?)?];
            if let Some(down) = action.text("_downAnimKey").filter(|s| !s.is_empty()) {
                keys.push(*names.get(down)?);
            }
            let playback = PlaybackRule::read(action)?.bind(views, &keys)?;
            return Some((action.text("_projectileKey"), 0., keys, playback));
        }
        let parts = Segments::in_mode(controllers, scene, action, mode, reload)?;
        let (begin, keys) = parts.bind(names, views)?;
        let playback = PlaybackRule::with_max(action, parts.max_scale)?.bind(views, &keys)?;
        Some((action.text("_projectileKey"), begin, keys, playback))
    };
    let (shot, opener, keys, playback) = motion(0, "Attack", Some(0))?;
    let (second, break_opener, alternate, second_playback) = motion(1, "ReloadAttack", Some(1))?;
    let (reload, reload_opener, reload_keys, reload_playback) = motion(2, "Reload", None)?;
    let projectile = *projectiles.ordinary.get(shot?)?;
    if second != shot || alternate != keys || second_playback != playback || reload.is_some() {
        return None;
    }
    let reload_event = attack(views, &reload_keys);
    if reload_event.is_none()
        && views.iter().any(|v| {
            reload_keys
                .iter()
                .any(|key| v.get(*key).is_some_and(|clip| !clip.attack.is_empty()))
        })
    {
        return None;
    }
    Some(Cycle {
        projectile,
        event: attack(views, &keys)?,
        playback,
        motion: HunterMotion {
            attack_opener: opener,
            break_opener,
            reload_opener,
            reload_playback,
            reload_event,
        },
    })
}

fn check_fill_mode(
    scene: &Scene<'_>,
    controllers: &Scene<'_>,
    action: &Fields<'_>,
    names: &BTreeMap<&str, &str>,
    views: &[Clips<'_>],
    expected: HunterMotion,
) -> Option<()> {
    let object = action.reference("m_GameObject")?;
    let mode = scene.parent(scene.parent(object)?)?;
    let parts = Segments::in_mode(controllers, scene, action, mode, true)?;
    let (begin, keys) = parts.bind(names, views)?;
    let playback = PlaybackRule::with_max(action, parts.max_scale)?.bind(views, &keys)?;
    counter(
        one(controllers.components.values().filter(|c| {
            c.reference("m_GameObject") == Some(object)
                && c.field("_forceFinishBuffOnCastEnd").is_some()
        }))?,
        true,
    )?;
    (action.field("_allowNoTarget") == Some(&[1])
        && action.text("_projectileKey").is_none()
        && begin == expected.reload_opener
        && playback == expected.reload_playback
        && expected.reload_event.is_none()
        && views.iter().all(|v| {
            keys.iter()
                .all(|key| v.get(*key).is_some_and(|c| c.attack.is_empty()))
        }))
    .then_some(())
}

pub(super) fn bind(
    file: &[u8],
    scene: &Scene<'_>,
    group: &Fields<'_>,
    names: &BTreeMap<&str, &str>,
    views: &[Clips<'_>],
    projectiles: &Projectiles,
    id: &str,
) -> Option<Binding> {
    let controllers = Scene::parse(
        file,
        &["_modes", "_oneshotAnim", "_triggerValidType", "_startEvent"],
    )?;
    let base = cycle(scene, &controllers, group, names, views, projectiles)?;
    let mut profile = Profile {
        start: names
            .get("Born")
            .and_then(|name| common(views, |c| once(&c.get(*name)?.start))),
        opener: Some(base.motion.attack_opener),
        attack: Some(base.event),
        playback: Some(base.playback),
        projectile_required: true,
        projectile_speed: Some(base.projectile.speed),
        projectile_arc: base.projectile.arc,
        ordinary_slots: projectiles.ordinary_slots.get(id).copied(),
        hunter: Some(base.motion),
        ..Profile::default()
    };
    let slot = projectiles
        .hunter_skills
        .get(id)
        .copied()
        .flatten()
        .and_then(|(slot, skill)| {
            let root = one(controllers.components.values().filter(|m| {
                m.enabled()
                    && m.field("_traitAbility").is_some()
                    && m.reference("m_GameObject").and_then(|g| scene.name(g)) == Some(id)
            }))?;
            let modes = root.field("_modes")?;
            let action = |index| mode_action(scene, modes, index);
            if !std::ptr::eq(action(0)?, group) {
                return None;
            }
            let (shot, time, playback) = match skill {
                HunterSkill::Strike(shot, rule) => {
                    let keys = [*names.get("Skill_1")?, *names.get("Skill_Down_1")?];
                    (shot, attack(views, &keys)?, rule.bind(views, &keys)?)
                }
                HunterSkill::SlowReload => {
                    let active = cycle(scene, &controllers, action(1)?, names, views, projectiles)?;
                    profile.hunter_skill = Some(active.motion);
                    (active.projectile, active.event, active.playback)
                }
                HunterSkill::FillFirst => {
                    // 3/6 为开技能后强制装满的模式，4/5 为满弹后的射击模式。
                    let down_begin = *names.get("Skill_Down_3_Begin")?;
                    let down = one(views.iter().filter(|v| v.contains_key(down_begin)))?;
                    let down_views = std::slice::from_ref(down);
                    let active = cycle(scene, &controllers, action(4)?, names, views, projectiles)?;
                    let alternate = cycle(
                        scene,
                        &controllers,
                        action(5)?,
                        names,
                        down_views,
                        projectiles,
                    )?;
                    if active != alternate || active.motion.attack_opener != 0. {
                        return None;
                    }
                    check_fill_mode(scene, &controllers, action(3)?, names, views, active.motion)?;
                    check_fill_mode(
                        scene,
                        &controllers,
                        action(6)?,
                        names,
                        down_views,
                        active.motion,
                    )?;
                    let begin = common(views, |v| {
                        Some(v.get(*names.get("Skill_3_Begin")?)?.duration)
                    })?;
                    if begin <= 0. || down.get(down_begin)?.duration != begin {
                        return None;
                    }
                    profile.skill_start = Some(begin);
                    profile.hunter_skill = Some(active.motion);
                    (active.projectile, active.event, active.playback)
                }
            };
            profile.skill_attack = Some(time);
            profile.skill_playback = Some(playback);
            profile.skill_projectile_speed = Some(shot.speed);
            profile.skill_projectile_arc = shot.arc;
            Some(slot)
        });
    Some(Binding {
        slot,
        slots: Vec::new(),
        profile,
    })
}
