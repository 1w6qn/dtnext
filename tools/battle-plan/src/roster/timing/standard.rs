mod doll;
mod hunter;
mod opener;
pub(super) mod returning;
mod scene;
mod skill_modes;

use super::{Arc, Falling, Profile, Projectile, Projectiles, common, events, field, once};
pub(super) use scene::{Fields, Scene};
use std::collections::BTreeMap;

pub(super) fn one<T>(mut rows: impl Iterator<Item = T>) -> Option<T> {
    let value = rows.next()?;
    rows.next().is_none().then_some(value)
}

// 只接受默认模式直接引用的普通攻击。组合模式、子攻击和技能共用的
// 同名动作必须先证明其选择规则，不能据名称选一条时间轴。
fn primary<'a>(scene: &'a Scene<'_>, id: &str, branch: Option<&str>) -> Option<&'a Fields<'a>> {
    let mode = one(scene.components.values().filter(|mode| {
        let Some(go) = mode.reference("m_GameObject") else {
            return false;
        };
        let modes = scene.parent(go);
        mode.field("_attack").is_some()
            && (scene.name(go) == Some("Default")
                || branch == Some("watchman") && scene.name(go) == Some("default"))
            && modes.and_then(|node| scene.name(node)) == Some("Modes")
            && modes
                .and_then(|node| scene.parent(node))
                .and_then(|root| scene.name(root))
                == Some(id)
    }))?;
    let attack = scene.components.get(&mode.reference("_attack")?)?;
    let go = attack.reference("m_GameObject")?;
    let body = scene.parent(go)?;
    if !mode.enabled()
        || !attack.enabled()
        || scene.name(go) != Some("Attack")
        || scene.name(body) != Some("Body")
        || scene.parent(body) != mode.reference("m_GameObject")
    {
        return None;
    }
    if branch == Some("dollkeeper")
        && simple(attack)
        && attack.text("_upAnimKey") == Some("")
        && attack.text("_downAnimKey") == Some("")
    {
        return Some(attack);
    }
    let keys = ["_animKey", "_upAnimKey", "_downAnimKey"];
    for remap in scene
        .components
        .values()
        .filter(|m| m.reference("m_GameObject") == mode.reference("m_GameObject"))
    {
        if remap
            .values("fromAnimKey")
            .iter()
            .any(|from| !from.is_empty() && keys.iter().any(|key| attack.field(key) == Some(*from)))
        {
            return None;
        }
    }
    Some(attack)
}

fn single_event(attack: &Fields<'_>) -> bool {
    event_mode(attack, 0)
}

fn event_mode(attack: &Fields<'_>, mode: i32) -> bool {
    attack.field("_waitForAttackEvent") == Some(&[1])
        && attack.number("_preDelay") == Some(0.)
        && attack.field("_timeMode") == Some(&mode.to_le_bytes())
        && attack.field("_additionalTimes").is_none_or(|v| v == [0; 4])
        && attack.field("_triggerDelta").is_none_or(|v| v == [0; 4])
}

pub(super) fn simple(attack: &Fields<'_>) -> bool {
    single_event(attack) && attack.text("_animKey").is_some_and(|key| !key.is_empty())
}

fn aliases<'a>(scene: &Scene<'a>) -> Option<BTreeMap<&'a str, &'a str>> {
    let skin = one(scene.components.values().filter(|m| {
        m.reference("m_GameObject").and_then(|go| scene.name(go)) == Some("DefaultSkin")
            && !m.values("animKey").is_empty()
    }))?;
    animation_map(skin)
}

pub(super) fn animation_map<'a>(skin: &Fields<'a>) -> Option<BTreeMap<&'a str, &'a str>> {
    let keys = skin.values("animKey");
    let names = skin.values("animName");
    let speeds = skin.values("speed");
    if keys.len() != names.len() || keys.len() != speeds.len() {
        return None;
    }
    let mut out = BTreeMap::new();
    for ((key, name), speed) in keys.iter().zip(names).zip(speeds) {
        let key = std::str::from_utf8(key).ok()?;
        let name = std::str::from_utf8(name).ok()?;
        let raw = (*speed == 1_f32.to_le_bytes() && !name.is_empty()).then_some(name);
        if out.insert(key, raw).is_some() {
            return None;
        }
    }
    Some(
        out.into_iter()
            .filter_map(|(key, name)| Some((key, name?)))
            .collect(),
    )
}

fn views<'a>(file: &'a [u8], id: &str) -> Option<[events::Clips<'a>; 2]> {
    let key = format!("{id}.skel");
    let mut clips = Vec::new();
    for object in dtnext_unityfs::objects(file, 49).ok()? {
        let name = field(object)?;
        if name != key.as_bytes() {
            continue;
        }
        let data = field(object.get(4 + name.len().next_multiple_of(4)..)?)?;
        clips.push(events::discover(data)?);
    }
    clips.try_into().ok()
}

pub(super) fn read(
    pack: &[u8],
    art: &[u8],
    id: &str,
    branch: Option<&str>,
    projectiles: &Projectiles,
) -> Result<super::Binding, &'static str> {
    let pack = dtnext_unityfs::open(pack).map_err(|_| "pack")?;
    let file = pack.serialized_file().map_err(|_| "pack_file")?;
    let prefab = file;
    let markers = if branch == Some("dollkeeper") {
        [
            "_attack",
            "_animKey",
            "fromAnimKey",
            "_selector",
            "_targetSide",
        ]
    } else {
        [
            "_attack",
            "_animKey",
            "fromAnimKey",
            "_abilityConfigs",
            "_pluginName",
        ]
    };
    let scene = Scene::parse(file, &markers).ok_or("pack_scene")?;
    let attack = primary(&scene, id, branch).ok_or("not_direct")?;
    let hologram = branch == Some("dollkeeper") && doll::range_only(&scene, attack);
    let hunter = attack.field("_abilityConfigs").is_some();
    if hunter
        && !scene
            .components
            .values()
            .any(|m| m.enabled() && m.text("_pluginName") == Some("hunter_bullet_bar_plugin"))
    {
        return Err("not_direct");
    }
    let segments = if hunter || hologram || simple(attack) {
        None
    } else {
        Some(opener::Segments::read(prefab, &scene, attack).ok_or("complex")?)
    };
    let art = dtnext_unityfs::open(art).map_err(|_| "art")?;
    let file = art.serialized_file().map_err(|_| "art_file")?;
    let skin = Scene::parse(file, &["animKey"]).ok_or("skin_scene")?;
    let names = aliases(&skin).ok_or("aliases")?;
    let views = views(file, id).ok_or("event_table")?;
    if hunter {
        return hunter::bind(prefab, &scene, attack, &names, &views, projectiles, id)
            .ok_or("hunter");
    }
    let start = names
        .get("Born")
        .and_then(|name| common(&views, |clips| once(&clips.get(*name)?.start)));
    let doll = if branch == Some("dollkeeper") {
        doll::bind(prefab, &scene, attack, &names, &views, projectiles, id)
    } else {
        None
    };
    if hologram {
        let stand = doll
            .filter(|d| d.attack.is_some() && d.opener.is_some())
            .ok_or("hologram")?;
        return Ok(super::Binding {
            slot: None,
            slots: Vec::new(),
            profile: Profile {
                start,
                doll: Some(stand),
                ..Profile::default()
            },
        });
    }
    let (opener, mut keys) = if let Some(parts) = &segments {
        let (duration, keys) = parts.bind(&names, &views).ok_or("opener")?;
        (Some(duration), keys)
    } else {
        let key = if branch == Some("dollkeeper") {
            doll::attack_key(&scene, attack)
        } else {
            attack.text("_animKey")
        };
        let base = key.and_then(|key| names.get(key)).ok_or("aliases")?;
        (None, vec![*base])
    };
    let pick_event = if segments.is_some() {
        super::attack
    } else {
        super::first_attack
    };
    let time = pick_event(&views, &keys).ok_or("time")?;
    for field in ["_upAnimKey", "_downAnimKey"] {
        if let Some(key) = attack.text(field).filter(|k| !k.is_empty()) {
            keys.push(*names.get(key).ok_or("direction")?);
        }
    }
    pick_event(&views, &keys).ok_or("direction")?;
    let missile = attack.text("_projectileKey").filter(|key| !key.is_empty());
    let flight = missile
        .and_then(|key| projectiles.ordinary.get(key).copied())
        .filter(|p| {
            p.arc.is_none()
                || (attack
                    .field("_projectileDestination")
                    .is_none_or(|v| v == [0; 4])
                    && attack.field("_useMountGroup").is_none_or(|v| v == [0])
                    && attack
                        .field("_extraProjectileKeys")
                        .is_none_or(|v| v == [0; 4]))
        });
    // ThreePartOneshotAnimation 以控制器自身限速。已识别控制器的 End 为空，
    // 普通周期只含 Oneshot，首次攻击再由调用方计入 Begin。
    let rule = match segments {
        Some(parts) => super::PlaybackRule::with_max(attack, parts.max_scale),
        None => super::PlaybackRule::read(attack),
    };
    let mut profile = Profile {
        start,
        opener,
        doll,
        attack: Some(time),
        playback: rule.and_then(|p| p.bind(&views, &keys)),
        projectile_required: missile.is_some() || attack.field("_projectileDestination").is_some(),
        projectile_speed: flight.map(|p| p.speed),
        projectile_arc: flight.and_then(|p| p.arc),
        ordinary_slots: projectiles.ordinary_slots.get(id).copied(),
        ..Profile::default()
    };
    let slot = if flight.is_none()
        && let Some(spec) = missile.and_then(|key| projectiles.returning.get(key))
    {
        returning::bind(projectiles, id, prefab, &names, &views, *spec, &mut profile)
    } else {
        None
    };
    let mut binding = super::Binding {
        slot,
        slots: Vec::new(),
        profile,
    };
    if let Some(skills) = projectiles.rifle_modes.get(id)
        && let Some(modes) = Scene::parse(prefab, &["_modes"])
        && let Some(root) = one(modes.components.values().filter(|m| {
            m.enabled()
                && m.field("_modes").is_some()
                && m.reference("m_GameObject").and_then(|go| modes.name(go)) == Some(id)
        }))
        && let Some(list) = root.field("_modes")
        && returning::mode_action(&scene, list, 0).is_some_and(|a| std::ptr::eq(a, attack))
    {
        let mut first = None;
        for (&slot, &index) in skills {
            let Some(shot) = returning::mode_action(&scene, list, index)
                .and_then(|a| rifle_shot(&scene, a, &names, &views, projectiles))
            else {
                continue;
            };
            if let Some(previous) = first {
                if previous == shot {
                    binding.slots.push(slot);
                }
            } else {
                let (_, begin, time, playback, projectile) = shot;
                binding.slot = Some(slot);
                binding.profile.skill_start = Some(begin);
                binding.profile.skill_attack = Some(time);
                binding.profile.skill_playback = Some(playback);
                binding.profile.skill_projectile_speed = Some(projectile.speed);
                binding.profile.skill_projectile_arc = projectile.arc;
                first = Some(shot);
            }
        }
    }
    Ok(binding)
}

fn rifle_shot<'a>(
    scene: &Scene<'_>,
    action: &Fields<'a>,
    names: &BTreeMap<&str, &str>,
    views: &[events::Clips<'_>],
    projectiles: &Projectiles,
) -> Option<(&'a str, f32, f32, super::Playback, Projectile)> {
    if !action.enabled()
        || !simple(action)
        || action.text("_animKey")? != "Skill_Loop"
        || action.text("_downAnimKey")? != "Skill_Down_Loop"
        || action.text("_upAnimKey")? != ""
    {
        return None;
    }
    let mode = scene.parent(scene.parent(action.reference("m_GameObject")?)?)?;
    if scene.components.values().any(|c| {
        c.reference("m_GameObject") == Some(mode)
            && c.values("fromAnimKey")
                .iter()
                .any(|v| matches!(*v, b"Skill_Loop" | b"Skill_Down_Loop" | b"Skill_Begin"))
    }) {
        return None;
    }
    let key = action.text("_projectileKey")?;
    let shot = *projectiles.ordinary.get(key).filter(|p| p.arc.is_none())?;
    let begin = common(views, |clips| {
        let clip = clips.get(*names.get("Skill_Begin")?)?;
        (clip.attack.is_empty() && clip.duration > 0.).then_some(clip.duration)
    })?;
    let keys = [*names.get("Skill_Loop")?, *names.get("Skill_Down_Loop")?];
    let time = super::first_attack(views, &keys)?;
    let play = super::PlaybackRule::read(action)?.bind(views, &keys)?;
    Some((key, begin, time, play, shot))
}

// 普通链弹在抵达时用关联的选择器判断命中。这里只取飞行速度，
// 不把间隔初值当作后续各跳的耗时，也不将技能弹体视为普通攻击。
fn chain_target(scene: &Scene<'_>, root: i64, key: &str, components: &[&Fields<'_>]) -> Option<()> {
    let side = match key {
        "projectile_leizi"
        | "projectile_chr_halo"
        | "projectile_chr_pasngr"
        | "projectile_chr_pudd" => 2_i32,
        "projectile_chr_peper"
        | "projectile_chr_papyrs"
        | "projectile_chr_monstr"
        | "projectile_chr_turdus" => 1,
        _ => return None,
    };
    let hit = one(components
        .iter()
        .filter(|m| m.field("_intervalBbKey").is_some()))?;
    let selector = scene.components.get(&hit.reference("_selector")?)?;
    let go = selector.reference("m_GameObject")?;
    (hit.field("_useChainPrefix") == Some(&[1])
        && hit.field("_onlyCheckHitWhenReachTarget") == Some(&[1])
        && hit.field("_hitPasserby") == Some(&[0])
        && hit.field("_selectTargetOnce") == Some(&[0])
        && hit.field("_waitFirstPeriod") == Some(&[0])
        && hit.text("_intervalBbKey") == Some("interval")
        && hit.number("_interval") == Some(0.)
        && selector.enabled()
        && scene.parent(go) == Some(root)
        && matches!(scene.name(go), Some("Range" | "Selector"))
        && selector.field("_targetSide") == Some(&side.to_le_bytes())
        && selector.field("_targetCategory") == Some(&1_i32.to_le_bytes())
        && selector.field("_targetMotion") == Some(&3_i32.to_le_bytes())
        && if side == 1 {
            selector.field("_filterType") == Some(&39_i32.to_le_bytes())
        } else {
            selector.field("_fixAllowRepetitionIfNoTarget") == Some(&[0])
        })
    .then_some(())
}

// 普通抛物组件无 _moveType，且 _delayAfterReached 是单字节开关。
// 高度与阈值保留原值，不能由它们推定起点、终点或固定飞行时间。
fn paracurve(target: &Fields<'_>, motion: &Fields<'_>) -> Option<Arc> {
    if target.field("_alwaysHitTraceTargetInTheEnd") != Some(&[1])
        || target.field("_alwaysHitTraceTargetWhenReached") != Some(&[0])
        || target.field("_canHitSameTargetMultipleTimes") != Some(&[0])
        || !matches!(target.field("_hitNumType"), Some([1] | [2]))
        || target.field("_lifeTimeType") != Some(&[1])
        || target.text("_randomDelayToBornKey") != Some("")
        || target.text("_maxHitNumBBKey") != Some("")
        || motion.field("_forceReachedWhenTimeup") != Some(&[1])
        || motion.field("_useDynamicSpeed").is_some()
        || motion.field("_deltaSpeedPerSec").is_some()
        || motion.number("_onlyReachedInTime") != Some(0.)
        || motion.number("_delayTime") != Some(0.)
        || motion.field("_randomHeightRange") != Some(&[0; 8])
        || [
            "_delayAfterReached",
            "_updateDelayTimeOnlyOnce",
            "_comeBack",
            "_inverseParacurve",
            "_randomInverseParacurve",
            "_useRandomHeight",
            "_useSourceDirection",
            "_useTargetDirection",
            "_useStartToTarget",
            "_flyToPredefinedLocation",
            "_resetToTargetPosWhenReached",
            "_forceResetToTargetPosWhenReached",
            "_fixProjectileZWhenReached",
            "_fixOnProjectileReached",
            "_handleWithIBuildableTarget",
        ]
        .iter()
        .any(|k| motion.field(k) != Some(&[0]))
    {
        return None;
    }
    Arc::new(
        motion.number("_raiseHeight")?,
        motion.number("_noRaiseHeightThreshold")?,
    )
}

fn projectile(
    scene: &Scene<'_>,
    root: i64,
    key: &str,
    components: &[&Fields<'_>],
) -> Option<Projectile> {
    let target = one(components
        .iter()
        .filter(|m| m.field("_alwaysHitTraceTargetInTheEnd").is_some()))?;
    let motion = one(components.iter().filter(|m| m.field("_speed").is_some()))?;
    let speed = motion.number("_speed").filter(|v| *v > 0.)?;
    if target.field("_stopAfterMaxHit") != Some(&[1])
        || target.field("_maxHitNum") != Some(&1_i32.to_le_bytes())
        || target.number("_randomDelayToBorn") != Some(0.)
        || motion.field("_flyToTargetLocationOnly") != Some(&[0])
    {
        return None;
    }
    if motion.field("_moveType").is_none() {
        return Some(Projectile {
            speed,
            arc: Some(paracurve(target, motion)?),
        });
    }
    if motion.field("_moveType") != Some(&1_i32.to_le_bytes())
        || motion.field("_useDynamicSpeed") != Some(&[0])
        || [
            "_delayToStart",
            "_delayToReachAfterHit",
            "_delayAfterReached",
            "_deltaSpeedPerSec",
        ]
        .iter()
        .any(|key| motion.number(key) != Some(0.))
    {
        return None;
    }
    match target.field("_alwaysHitTraceTargetInTheEnd")? {
        [1] => {}
        [0] if target.field("_hitNumType") == Some(&[2])
            && target.field("_canHitSameTargetMultipleTimes") == Some(&[0]) =>
        {
            chain_target(scene, root, key, components)?;
        }
        _ => return None,
    }
    Some(Projectile { speed, arc: None })
}

fn falling(projectile: Projectile, components: &[&Fields<'_>]) -> Option<Falling> {
    let motion = one(components.iter().filter(|m| m.field("_speed").is_some()))?;
    let hit = one(components
        .iter()
        .filter(|m| m.field("_onlyCheckHitWhenReachTarget").is_some()))?;
    if projectile.arc.is_some()
        || hit.field("_onlyCheckHitWhenReachTarget") != Some(&[1])
        || hit.field("_goThroughWall") != Some(&[1])
        || hit.field("_ignoreCamouflage") != Some(&[1])
        || motion.text("_speedKey") != Some("")
        || motion.number("_onlyReachedInTime") != Some(0.)
        || motion.field("_comeBack") != Some(&[0])
        || motion.field("_randomOffset") != Some(&[0; 12])
    {
        return None;
    }
    Some(Falling {
        speed: projectile.speed,
        falling_time: motion.number("_fallingTime").filter(|v| *v > 0.)?,
        falling_speed: motion.number("_fallingSpeed").filter(|v| *v > 0.)?,
    })
}

pub(super) fn projectiles(bytes: &[u8]) -> Option<Projectiles> {
    let bundle = dtnext_unityfs::open(bytes).ok()?;
    let file = bundle.serialized_file().ok()?;
    let scene = Scene::parse(
        file,
        &[
            "_speed",
            "_alwaysHitTraceTargetInTheEnd",
            "_intervalBbKey",
            "_targetSide",
            "_onlyCheckHitWhenReachTarget",
        ],
    )?;
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for field in scene.components.values().filter(|m| m.enabled()) {
        if let Some(go) = field.reference("m_GameObject") {
            groups.entry(go).or_default().push(field);
        }
    }
    let mut result = BTreeMap::new();
    let mut bombs = BTreeMap::new();
    let mut returning = BTreeMap::new();
    for (&id, &name) in &scene.names {
        if let Some(key) = name.strip_suffix("_logic") {
            let value = groups
                .get(&id)
                .and_then(|group| projectile(&scene, id, key, group));
            let round_trip = value
                .is_none()
                .then(|| returning::missile(groups.get(&id)?))
                .flatten();
            returning
                .entry(key)
                .and_modify(|v| *v = None)
                .or_insert(round_trip);
            result.entry(key).and_modify(|v| *v = None).or_insert(value);
        }
    }
    // 一部分普通弹体的逻辑直接挂在预制体根节点。已有独立逻辑节点时，
    // 即使该节点不能验证，也不借用同名根节点的速度。
    if let Some(assets) = Scene::assets(file) {
        let mut direct = BTreeMap::new();
        for (path, id) in assets {
            let Some(key) = path
                .strip_prefix("dyn/battle/prefabs/[uc]projectiles/")
                .and_then(|p| p.strip_suffix(".prefab"))
                .filter(|k| k.starts_with("projectile_") && !k.ends_with("_logic"))
            else {
                continue;
            };
            if result.contains_key(key) || scene.name(id) != Some(key) {
                continue;
            }
            let value = groups
                .get(&id)
                .and_then(|group| projectile(&scene, id, key, group));
            if matches!(key, "projectile_bombd" | "projectile_bombd_2") {
                let drop = value.and_then(|v| falling(v, groups.get(&id)?));
                bombs.entry(key).and_modify(|v| *v = None).or_insert(drop);
                continue;
            }
            direct.entry(key).and_modify(|v| *v = None).or_insert(value);
        }
        result.append(&mut direct);
    }
    Some(Projectiles {
        ordinary: result
            .into_iter()
            .filter_map(|(key, value)| Some((key.to_owned(), value?)))
            .collect(),
        bombs: bombs
            .into_iter()
            .filter_map(|(key, value)| Some((key.to_owned(), value?)))
            .collect(),
        returning: returning
            .into_iter()
            .filter_map(|(key, value)| Some((key.to_owned(), value?)))
            .collect(),
        ..Projectiles::default()
    })
}
