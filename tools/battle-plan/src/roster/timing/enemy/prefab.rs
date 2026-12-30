mod spine_json;

use super::{Attack, Binding, Hitbox, Scene, Steering, bomb, modes};
use crate::roster::timing::{
    PlaybackRule, Projectile, Projectiles, events, first_attack, once,
    standard::{Fields, animation_map, one, simple},
};
use std::collections::BTreeMap;

pub(super) const FIELDS: &[&str] = &[
    "m_Radius",
    "m_Component",
    "_steeringFactor",
    "_modes",
    "_replaceAnimPairs",
    "_combat",
    "_waitForAttackEvent",
    "_maxTriggerTime",
    "_overrideSearchTargetTick",
    "_animations",
    "skeletonDataAsset",
];

impl Steering {
    fn read(scene: &Scene<'_>, root: i64) -> Option<Self> {
        // 预制体没有序列化 Enemy._moveController，实际参数在同一根对象的独立组件上。
        let controller = scene.root_component(root, "_steeringFactor")?;
        let positive = |key| controller.number(key).filter(|v| *v > 0.);
        Some(Self {
            factor: positive("_steeringFactor")?,
            max_force: positive("_maxSteeringForce")?,
            half_width: positive("_halfBodyWidth")?,
            custom: controller.field("_separationForceFactor").is_some()
                || controller.field("_accelerationFactor").is_some(),
        })
    }
}

pub(super) struct Prefab {
    pub(super) archive: String,
    pub(super) attack_gap: &'static str,
    skeleton: i64,
    melee: Option<Track>,
    ranged: Option<Track>,
    bomb: Option<bomb::Cast>,
    born: Option<String>,
}

struct Track {
    playback: Option<PlaybackRule>,
    animations: Vec<String>,
    endings: Vec<String>,
    flight: Option<Projectile>,
    projectile: bool,
}

impl Track {
    fn read(
        scene: &Scene<'_>,
        mode: &modes::Mode<'_>,
        ranged: bool,
        aliases: &BTreeMap<&str, &str>,
        speeds: &Projectiles,
    ) -> Option<Self> {
        // 近战和远程由模式中的引用区分，两者允许共用同一动作。
        let key = if ranged { "_attack" } else { "_combat" };
        let action = scene.components.get(&mode.fields.reference(key)?)?;
        let go = action.reference("m_GameObject")?;
        let body = scene.parent(go)?;
        if !action.enabled()
            || !simple(action)
            || !matches!(scene.name(go), Some("Attack" | "Combat"))
            || scene.name(body) != Some("Body")
            || scene.parent(body) != mode.fields.reference("m_GameObject")
            || action
                .field("_extraProjectileKeys")
                .is_some_and(|v| v != [0; 4])
        {
            return None;
        }
        if ranged {
            let trigger = scene
                .components
                .get(&mode.fields.reference("_attackTrigger")?)?;
            let trigger_go = trigger.reference("m_GameObject")?;
            let parent = scene.parent(trigger_go)?;
            if !trigger.enabled()
                || trigger.field("_overrideSearchTargetTick").is_none()
                || !matches!(
                    scene.name(trigger_go),
                    Some("Trigger" | "Selector" | "AttackSelector" | "SelectorTrigger")
                )
                || !(parent == go
                    || scene.name(parent) == Some("Selector") && scene.parent(parent) == Some(go))
            {
                return None;
            }
        }
        let mut animations = vec![mode.animation(action.text("_animKey")?, aliases)?];
        for field in ["_upAnimKey", "_downAnimKey"] {
            if let Some(extra) = action.text(field).filter(|s| !s.is_empty()) {
                animations.push(mode.animation(extra, aliases)?);
            }
        }
        let mut endings = Vec::new();
        for key in [
            Some(action.text("_endAnimKey")?),
            action.text("_upEndAnimKey"),
            action.text("_downEndAnimKey"),
        ]
        .into_iter()
        .flatten()
        {
            if !matches!(key, "" | "Idle" | "Move") {
                endings.push(mode.animation(key, aliases)?);
            }
        }
        let key = action.text("_projectileKey").filter(|s| !s.is_empty());
        let destination = action.field("_projectileDestination");
        let flight = if destination == Some(&[0; 4]) {
            key.and_then(|key| speeds.ordinary.get(key).copied())
                .filter(|p| {
                    p.arc.is_none() || action.field("_useMountGroup").is_none_or(|v| v == [0])
                })
        } else {
            None
        };
        Some(Self {
            playback: PlaybackRule::read(action),
            animations,
            endings,
            flight,
            projectile: key.is_some() || destination.is_some(),
        })
    }

    fn shared(
        scene: &Scene<'_>,
        modes: &[modes::Mode<'_>],
        ranged: bool,
        aliases: &BTreeMap<&str, &str>,
        speeds: &Projectiles,
    ) -> Option<Self> {
        // 索引不表示切换时机，每一模式都必须能证明该侧普攻。各动作的
        // 首个 OnAttack 还须在 resolve 中逐个核对。弹速或弹道参数有分歧时只保留出手点。
        let mut tracks = modes
            .iter()
            .map(|mode| Self::read(scene, mode, ranged, aliases, speeds));
        let mut shared = tracks.next()??;
        for track in tracks {
            let track = track?;
            if shared.projectile != track.projectile {
                return None;
            }
            if shared.flight != track.flight {
                shared.flight = None;
            }
            if shared.playback != track.playback {
                shared.playback = None;
            }
            shared.animations.extend(track.animations);
            shared.endings.extend(track.endings);
        }
        Some(shared)
    }

    fn resolve(&self, clips: &events::Clips<'_>) -> Option<Attack> {
        for name in &self.endings {
            if !clips.get(name.as_str())?.attack.is_empty() {
                return None;
            }
        }
        let keys = self
            .animations
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        Some(Attack {
            attack: first_attack(std::slice::from_ref(clips), &keys)?,
            playback: self
                .playback
                .and_then(|p| p.bind(std::slice::from_ref(clips), &keys)),
            projectile_speed: self.flight.map(|p| p.speed),
            projectile_arc: self.flight.and_then(|p| p.arc),
            projectile_required: self.projectile,
        })
    }
}

fn animator<'a>(
    scene: &'a Scene<'_>,
    enemy: &Fields<'_>,
    root: i64,
) -> Option<(&'a Fields<'a>, &'a str, i64)> {
    let graphic = scene.components.get(&enemy.reference("_animator")?)?;
    let go = graphic.reference("m_GameObject")?;
    let spine = scene.components.get(&graphic.reference("_skeleton")?)?;
    let child = spine.reference("m_GameObject")?;
    let face = scene.parent(child)?;
    if !graphic.enabled()
        || !spine.enabled()
        || spine.number("timeScale") != Some(1.)
        || scene.parent(go) != Some(root)
        || scene.name(go) != Some("Graphic")
        || scene.name(child) != Some("Spine")
        || scene.name(face) != Some("FaceSwitcher")
        || scene.parent(face) != Some(go)
    {
        return None;
    }
    let (archive, id) = scene.external(spine.field("skeletonDataAsset")?)?;
    Some((graphic, archive, id))
}

impl Prefab {
    pub(super) fn read(
        scene: &Scene<'_>,
        id: &str,
        root: i64,
        speeds: &Projectiles,
        base: &mut Binding,
    ) -> Result<Self, &'static str> {
        if scene.name(root) != Some(id) {
            return Err("prefab_name");
        }
        base.steering = Steering::read(scene, root);
        base.hitbox = scene.root_radii.get(&root).map(|&radius| Hitbox {
            x: 0.,
            y: 0.,
            radius,
        });
        let enemy = one(scene.components.values().filter(|m| {
            m.field("_modes").is_some() && m.reference("m_GameObject") == Some(root) && m.enabled()
        }))
        .ok_or("prefab_root")?;
        if let Some(delay) = enemy.number("_delayToBorn").filter(|v| *v >= 0.)
            && let Some([tile_only @ (0 | 1)]) = enemy.field("_onlyDelayToBornOnTileStart")
        {
            base.delay_to_born = Some(delay);
            base.only_delay_on_tile_start = *tile_only == 1;
        }
        let modes = modes::read(scene, enemy, root).ok_or("complex_mode")?;
        let no_attack = modes.iter().all(|m| {
            m.fields.reference("_combat") == Some(0) && m.fields.reference("_attack") == Some(0)
        });
        let (graphic, archive, skeleton) =
            animator(scene, enemy, root).ok_or(if no_attack { "no_attack" } else { "animator" })?;
        let aliases = animation_map(graphic).ok_or("aliases")?;
        let ranged = Track::shared(scene, &modes, true, &aliases, speeds);
        let melee = Track::shared(scene, &modes, false, &aliases, speeds);
        let bomb = bomb::Cast::read(scene, root, id, &modes, &aliases, speeds);
        let born = if enemy.field("_idleWhenBorn") == Some(&[0]) {
            let mut names = modes.iter().map(|mode| mode.animation("Born", &aliases));
            names
                .next()
                .flatten()
                .filter(|name| names.all(|n| n.as_ref() == Some(name)))
        } else {
            None
        };
        let attack_gap = if melee.is_some() || ranged.is_some() {
            "attack_event"
        } else if no_attack {
            "no_attack"
        } else if modes.len() > 1 {
            "no_shared_attack"
        } else {
            "complex_attack"
        };
        if melee.is_none() && ranged.is_none() && born.is_none() && bomb.is_none() {
            return Err(attack_gap);
        }
        Ok(Self {
            archive: archive.to_owned(),
            attack_gap,
            skeleton,
            melee,
            ranged,
            bomb,
            born,
        })
    }

    pub(super) fn resolve(&self, art: &Scene<'_>) -> Result<Binding, &'static str> {
        let asset = art.components.get(&self.skeleton).ok_or("skeleton_asset")?;
        let reference = asset
            .reference("skeletonJSON")
            .ok_or("skeleton_reference")?;
        let (name, data) = art.text_asset(reference).ok_or("skeleton_text")?;
        let clips = if name.ends_with(".skel") {
            events::discover(data)
        } else if !name.is_empty() && !name.contains('.') {
            spine_json::decode(data)
        } else {
            return Err("skeleton_format");
        }
        .ok_or("event_table")?;
        let melee = self.melee.as_ref().and_then(|track| track.resolve(&clips));
        let ranged = self.ranged.as_ref().and_then(|track| track.resolve(&clips));
        let bomb = self.bomb.as_ref().and_then(|cast| cast.resolve(&clips));
        let start = self
            .born
            .as_ref()
            .and_then(|key| once(&clips.get(key.as_str())?.start));
        if melee.is_none() && ranged.is_none() && start.is_none() && bomb.is_none() {
            return Err(self.attack_gap);
        }
        Ok(Binding {
            melee,
            ranged,
            bomb,
            start,
            ..Binding::default()
        })
    }
}
