use super::super::{DollMotion, PlaybackRule, attack, once};
use super::{
    Fields, Projectiles, Scene, events::Clips, one, opener::Segments, returning::mode_action,
    simple,
};
use std::collections::BTreeMap;

pub(super) fn range_only(scene: &Scene<'_>, action: &Fields<'_>) -> bool {
    action.field("_waitForAttackEvent").is_none()
        && action.field("_animKey").is_none()
        && action
            .reference("_selector")
            .and_then(|id| scene.components.get(&id))
            .is_some_and(|selector| {
                selector.enabled()
                    && selector.reference("m_GameObject").is_some_and(|object| {
                        scene.name(object) == Some("RangeToShow")
                            && scene.parent(object) == action.reference("m_GameObject")
                    })
            })
}

// 同一动作键在本体和替身的 AnimatorHooker 上可以指向不同动画。
pub(super) fn attack_key<'a>(scene: &Scene<'a>, action: &Fields<'a>) -> Option<&'a str> {
    let key = action.text("_animKey")?;
    let mode = scene.parent(scene.parent(action.reference("m_GameObject")?)?)?;
    let mut replacement = None;
    for hook in scene.components.values().filter(|h| {
        h.reference("m_GameObject") == Some(mode) && !h.values("fromAnimKey").is_empty()
    }) {
        let from = hook.values("fromAnimKey");
        let to = hook.values("toAnimKey");
        if !hook.enabled() || from.len() != to.len() {
            return None;
        }
        for (&old, &new) in from.iter().zip(to) {
            if old == key.as_bytes()
                && replacement
                    .replace(std::str::from_utf8(new).ok()?)
                    .is_some()
            {
                return None;
            }
        }
    }
    Some(replacement.unwrap_or(key))
}

// 转场可能仅有一个固定视角。有多个视角时，片长和出手事件必须相同。
fn clip(
    action: &Fields<'_>,
    names: &BTreeMap<&str, &str>,
    views: &[Clips<'_>],
) -> Option<(f32, Option<f32>)> {
    if !action.enabled() || action.number("_preDelay")? != 0. {
        return None;
    }
    let key = *names.get(action.text("_animKey")?)?;
    let mut clips = views.iter().filter_map(|v| v.get(key));
    let first = clips.next()?;
    if first.duration <= 0.
        || first.attack.len() > 1
        || !clips.all(|c| c.duration == first.duration && c.attack == first.attack)
    {
        return None;
    }
    Some((first.duration, once(&first.attack)))
}

fn transition(
    scene: &Scene<'_>,
    to_stand: bool,
    names: &BTreeMap<&str, &str>,
    views: &[Clips<'_>],
) -> Option<(f32, f32, Option<f32>)> {
    one(scene.components.values().filter_map(|group| {
        let steps = group.field("_abilities")?;
        if !group.enabled()
            || group.field("_alwaysNext") != Some(&[1])
            || steps.len() != 40
            || steps[..4] != 3_i32.to_le_bytes()
        {
            return None;
        }
        let root = group.reference("m_GameObject")?;
        // 两个方向的子节点有时都叫 Die2Stand + StandBorn。方向按父能力区分。
        let name = scene.name(root)?;
        let direction = if to_stand {
            name == "Switch2Stand" || name.ends_with("[switch2stand]")
        } else {
            name == "Switch2Normal" || name.ends_with("[switch2normal]")
        };
        if !direction {
            return None;
        }
        let step = |index: usize| {
            let start = 4 + index * 12;
            let id = Fields::local_id(steps.get(start..start + 12)?)?;
            let act = scene.components.get(&id)?;
            let obj = act.reference("m_GameObject")?;
            if !act.enabled() || scene.parent(obj)? != root {
                return None;
            }
            Some((scene.name(obj)?, act))
        };
        let ("SwitchBegin", _) = step(0)? else {
            return None;
        };
        let (die, out) = step(1)?;
        let (born, enter) = step(2)?;
        if !(die == "Die2Stand" || !to_stand && die == "Die2Normal")
            || !matches!(born, "StandBorn" | "NormalBorn")
        {
            return None;
        }
        let (leave, _) = clip(out, names, views)?;
        let (enter, event) = clip(enter, names, views)?;
        Some((leave, enter, event))
    }))
}

pub(super) fn bind(
    file: &[u8],
    scene: &Scene<'_>,
    normal: &Fields<'_>,
    names: &BTreeMap<&str, &str>,
    views: &[Clips<'_>],
    projectiles: &Projectiles,
    id: &str,
) -> Option<DollMotion> {
    let groups = Scene::parse(
        file,
        &[
            "_modes",
            "_abilities",
            "_buffs",
            "_animKey",
            "_selector",
            "_attack",
        ],
    )?;
    let root = one(groups.components.values().filter(|r| {
        r.enabled()
            && r.field("_modes").is_some()
            && r.reference("m_GameObject").and_then(|obj| groups.name(obj)) == Some(id)
    }))?;
    let modes = root.field("_modes")?;
    if !std::ptr::eq(mode_action(scene, modes, 0)?, normal) {
        return None;
    }
    // 无普通攻击的替身也有占位能力，它只引用显示范围的选择器。
    let action = mode_action(&groups, modes, 1)?;
    let mode = scene.parent(scene.parent(action.reference("m_GameObject")?)?)?;
    if !action.enabled() || !matches!(scene.name(mode)?, "Stand" | "Stand-in") {
        return None;
    }
    let (switch_out, switch_in, arrival) = transition(&groups, true, names, views)?;
    let (return_out, return_in, _) = transition(&groups, false, names, views)?;
    let mut motion = DollMotion {
        switch_out,
        switch_in,
        return_out,
        return_in,
        arrival,
        opener: None,
        attack: None,
        playback: None,
        projectile_speed: None,
    };
    if action.field("_waitForAttackEvent").is_none() && action.field("_selector").is_some() {
        return motion.valid().then_some(motion);
    }
    let (keys, rule) = if simple(action) {
        if action.text("_upAnimKey")? != "" || action.text("_downAnimKey")? != "" {
            return None;
        }
        (
            vec![*names.get(attack_key(scene, action)?)?],
            PlaybackRule::read(action)?,
        )
    } else {
        let segments = Segments::read(file, scene, action)?;
        let (opener, keys) = segments.bind(names, views)?;
        motion.opener = Some(opener);
        (keys, PlaybackRule::with_max(action, segments.max_scale)?)
    };
    motion.attack = Some(attack(views, &keys)?);
    motion.playback = Some(rule.bind(views, &keys)?);
    if let Some(key) = action.text("_projectileKey").filter(|s| !s.is_empty()) {
        let shot = projectiles.ordinary.get(key).filter(|s| s.arc.is_none())?;
        motion.projectile_speed = Some(shot.speed);
    }
    motion.valid().then_some(motion)
}
