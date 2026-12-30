use super::{Bomb, Scene, modes::Mode};
use crate::roster::timing::{
    Falling, Projectiles, events, once,
    standard::{one, simple},
};
use std::collections::BTreeMap;

pub(super) struct Cast {
    animation: String,
    ending: String,
    flight: Falling,
}

impl Cast {
    pub(super) fn read(
        scene: &Scene<'_>,
        root: i64,
        id: &str,
        modes: &[Mode<'_>],
        aliases: &BTreeMap<&str, &str>,
        projectiles: &Projectiles,
    ) -> Option<Self> {
        let key = match id {
            "enemy_1040_bombd" => "projectile_bombd",
            "enemy_1040_bombd_2" => "projectile_bombd_2",
            _ => return None,
        };
        let [ready, spent] = modes else {
            return None;
        };
        let spent_go = spent.fields.reference("m_GameObject")?;
        let combat = scene.components.get(&spent.fields.reference("_combat")?)?;
        let combat_go = combat.reference("m_GameObject")?;
        let body = scene.parent(combat_go)?;
        // 投弹后的近战槽仍指向 EmptyCombat 占位组件，只有远程槽被清空。
        if scene.name(ready.fields.reference("m_GameObject")?) != Some("Default")
            || scene.name(spent_go) != Some("S1")
            || spent.fields.reference("_attack") != Some(0)
            || spent.fields.reference("_attackTrigger") != Some(0)
            || scene.parent(body) != Some(spent_go)
            || scene.name(body) != Some("Body")
            || scene.name(combat_go) != Some("EmptyCombat")
            || combat.text("_animKey") != Some("")
        {
            return None;
        }
        // 只有投弹技能引用真实的攻击动作，普通攻击槽的 MockCombat 不参与取时。
        let skill = one(scene.components.values().filter(|m| {
            let Some(go) = m.reference("m_GameObject") else {
                return false;
            };
            let skills = scene.parent(go);
            m.field("_maxTriggerTime").is_some()
                && scene.name(go) == Some("Boomb")
                && skills.and_then(|p| scene.name(p)) == Some("Skills")
                && skills.and_then(|p| scene.parent(p)) == Some(root)
        }))?;
        let go = skill.reference("m_GameObject")?;
        let trigger = scene.components.get(&skill.reference("_trigger")?)?;
        let child = trigger.reference("m_GameObject")?;
        if !skill.enabled()
            || skill.field("_maxTriggerTime") != Some(&1_i32.to_le_bytes())
            || skill.field("_ignoreSilence") != Some(&[1])
            || skill.field("_castLikeAttack") != Some(&[0])
            || !trigger.enabled()
            || scene.parent(child) != Some(go)
            || scene.name(child) != Some("Trigger")
            || trigger.field("_minTargetNum") != Some(&1_i32.to_le_bytes())
        {
            return None;
        }
        let action = one(scene.components.values().filter(|m| {
            m.reference("m_GameObject") == Some(go) && m.field("_waitForAttackEvent").is_some()
        }))?;
        if !action.enabled()
            || !simple(action)
            || action.text("_projectileKey") != Some(key)
            || action.field("_projectileDestination") != Some(&[0; 4])
            || action.field("_extraProjectileKeys") != Some(&[0; 4])
            || action.field("_useMountGroup") != Some(&[0])
            || action.number("_maxAnimScale") != Some(1.)
            || action.number("_escapeTime") != Some(0.)
            || action.text("_upAnimKey") != Some("")
            || action.text("_downAnimKey") != Some("")
        {
            return None;
        }
        Some(Self {
            animation: ready.animation(action.text("_animKey")?, aliases)?,
            ending: ready.animation(action.text("_endAnimKey")?, aliases)?,
            flight: *projectiles.bombs.get(key)?,
        })
    }

    pub(super) fn resolve(&self, clips: &events::Clips<'_>) -> Option<Bomb> {
        let clip = clips.get(self.animation.as_str())?;
        let release = once(&clip.attack)?;
        if !clips.get(self.ending.as_str())?.attack.is_empty()
            || !(0.0..=clip.duration).contains(&release)
            || clip.duration <= 0.
        {
            return None;
        }
        Some(Bomb {
            release,
            duration: clip.duration,
            speed: self.flight.speed,
            falling_time: self.flight.falling_time,
            falling_speed: self.flight.falling_speed,
        })
    }
}
