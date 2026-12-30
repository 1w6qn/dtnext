pub(crate) mod enemy;
mod events;
mod index;
mod playback;
use playback::PlaybackRule;
pub(crate) use playback::{Playback, Reset};
mod standard;

use anyhow::{Context, Result, ensure};
use dtnext_data::Package;
use events::Clips;
use index::Source;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) const MISSILES: &str = "battle/prefabs/[uc]projectiles.c4ef20.ab";
pub(crate) const SKILLS: &str = "battle/prefabs/[uc]skills.9ad938.ab";

pub(crate) fn uses(name: &str) -> bool {
    if let Some(file) = name
        .strip_prefix("battle/enm_pfb_")
        .or_else(|| name.strip_prefix("refs/arts/enm_art_"))
    {
        return file.ends_with(".ab")
            && file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'));
    }
    if name == MISSILES || name == SKILLS {
        return true;
    }
    if let Some(id) = name
        .strip_prefix("chararts/")
        .and_then(|s| s.strip_suffix(".ab"))
    {
        return plain_id(id);
    }
    if let Some(pack) = name.strip_prefix("charpack/")
        && let Some((id, _)) = pack.split_once('.')
    {
        return plain_id(id) && pack.ends_with(".ab") && !pack.contains(['/', '\\']);
    }
    false
}

fn plain_id(id: &str) -> bool {
    id.starts_with("char_") && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Arc {
    pub raise_height: f32,
    pub no_raise_height_threshold: f32,
}

impl Arc {
    fn new(raise_height: f32, no_raise_height_threshold: f32) -> Option<Self> {
        (raise_height.is_finite()
            && raise_height > 0.
            && no_raise_height_threshold.is_finite()
            && no_raise_height_threshold >= 0.)
            .then_some(Self {
                raise_height,
                no_raise_height_threshold,
            })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Projectile {
    speed: f32,
    arc: Option<Arc>,
}

#[derive(Clone, Copy)]
struct Falling {
    speed: f32,
    falling_time: f32,
    falling_speed: f32,
}

#[derive(Default)]
pub(crate) struct Projectiles {
    ordinary: BTreeMap<String, Projectile>,
    bombs: BTreeMap<String, Falling>,
    returning: BTreeMap<String, standard::returning::Missile>,
    returning_skills: BTreeMap<String, standard::returning::Skills>,
    ordinary_slots: BTreeMap<String, u8>,
    hunter_skills: BTreeMap<String, Option<(usize, HunterSkill)>>,
    rifle_modes: BTreeMap<String, BTreeMap<usize, usize>>,
}

#[derive(Clone, Copy)]
enum HunterSkill {
    Strike(Projectile, PlaybackRule),
    SlowReload,
    FillFirst,
}

pub(crate) fn projectiles(bytes: &[u8]) -> Projectiles {
    standard::projectiles(bytes).unwrap_or_default()
}

pub(crate) fn ordinary(
    pack: &[u8],
    art: &[u8],
    id: &str,
    branch: Option<&str>,
    speeds: &Projectiles,
) -> Result<Binding, &'static str> {
    standard::read(pack, art, id, branch, speeds)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    pub slot: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<usize>,
    pub profile: Profile,
}

impl Binding {
    pub(crate) fn select(&self, slot: usize) -> Profile {
        let mut timing = self.profile;
        let dedicated = Some(slot) == self.slot || self.slots.contains(&slot);
        timing.ordinary_slots = timing.ordinary_slots.and_then(|mask| {
            let bit = 1_u8.checked_shl(slot.checked_sub(1)?.try_into().ok()?)?;
            (mask & bit != 0 && !dedicated).then_some(bit)
        });
        if !dedicated {
            timing.hunter_skill = None;
            timing.skill_start = None;
            timing.skill_attack = None;
            timing.skill_playback = None;
            timing.skill_projectile_speed = None;
            timing.skill_projectile_arc = None;
            if let Some(spec) = &mut timing.returning {
                spec.additional_delay = None;
                if spec.strike_slot == Some(slot) {
                    timing.skill_attack = timing.attack;
                    timing.skill_playback = timing.playback;
                    timing.skill_projectile_speed = timing.projectile_speed;
                    timing.skill_projectile_arc = timing.projectile_arc;
                }
            }
        }
        timing
    }
}

pub(crate) fn library(
    pkg: &Package,
    read: impl Fn(&str, &str) -> Result<Option<Vec<u8>>>,
) -> Result<BTreeMap<String, Binding>> {
    let mut out = BTreeMap::new();
    for id in pkg
        .keys("character_table", "Characters")
        .context("missing_character_table")?
    {
        if let Some(source) = index::source(&id) {
            let slot = Some(source.slot);
            let profile = profile(&read, &id, source)?;
            if profile.attack.is_some() {
                out.insert(
                    id,
                    Binding {
                        slot,
                        slots: Vec::new(),
                        profile,
                    },
                );
            }
        }
    }
    Ok(out)
}

/// 默认外观原速动作上的相对秒数。OnAttack 不含弹道，Begin 片长不保证等于技能生效延迟。
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct Profile {
    pub start: Option<f32>,
    pub attack: Option<f32>,
    pub playback: Option<Playback>,
    pub skill_playback: Option<Playback>,
    pub skill_start: Option<f32>,
    pub skill_attack: Option<f32>,
    pub projectile_speed: Option<f32>,
    pub skill_projectile_speed: Option<f32>,
    pub projectile_arc: Option<Arc>,
    pub skill_projectile_arc: Option<Arc>,
    pub projectile_required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub returning: Option<Returning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opener: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordinary_slots: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hunter: Option<HunterMotion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hunter_skill: Option<HunterMotion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doll: Option<DollMotion>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DollMotion {
    pub switch_out: f32,
    pub switch_in: f32,
    pub return_out: f32,
    pub return_in: f32,
    pub arrival: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opener: Option<f32>,
    pub attack: Option<f32>,
    pub playback: Option<Playback>,
    pub projectile_speed: Option<f32>,
}

impl DollMotion {
    pub(crate) fn valid(self) -> bool {
        [
            self.switch_out,
            self.switch_in,
            self.return_out,
            self.return_in,
        ]
        .iter()
        .all(|&v| crate::stage::frames(v).is_ok_and(|f| f > 0))
            && self
                .arrival
                .is_none_or(|t| (0. ..=self.switch_in).contains(&t))
            && self.opener.is_none_or(|v| {
                self.attack.is_some() && crate::stage::frames(v).is_ok_and(|frames| frames > 0)
            })
            && self
                .playback
                .map_or(self.attack.is_none(), |p| p.valid(self.attack))
            && self
                .projectile_speed
                .is_none_or(|v| self.attack.is_some() && v.is_finite() && v > 0.)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HunterMotion {
    pub attack_opener: f32,
    pub break_opener: f32,
    pub reload_opener: f32,
    pub reload_playback: Playback,
    pub reload_event: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Returning {
    pub speed_scale: f32,
    pub delay: f32,
    pub life_time: f32,
    pub strike_slot: Option<usize>,
    pub additional_delay: Option<f32>,
}

impl Profile {
    fn no_custom_skill(self) -> bool {
        self.returning.is_none()
            && self.hunter_skill.is_none()
            && self.skill_start.is_none()
            && self.skill_attack.is_none()
            && self.skill_playback.is_none()
            && self.skill_projectile_speed.is_none()
            && self.skill_projectile_arc.is_none()
    }

    pub(crate) fn valid_ordinary_slots(self) -> bool {
        self.ordinary_slots.is_none_or(|mask| {
            (1..=7).contains(&mask)
                && self.attack.is_some()
                && (self.no_custom_skill() || self.hunter_skill.is_some())
        })
    }

    pub(crate) fn uses_ordinary_skill(self, skill: Option<&super::Skill>) -> bool {
        self.ordinary_slots.is_some_and(u8::is_power_of_two)
            && self.no_custom_skill()
            && matches!(
                skill,
                Some(super::Skill::Window {
                    range: None,
                    ammo: None,
                    shadow: None,
                    execute_scale: None,
                    all_targets: false,
                    stop_attack: false,
                    targets: None,
                    times: None,
                    effect: None,
                    attacks_by_block: false,
                    can_hit_air: false,
                    ..
                })
            )
    }

    pub(crate) fn valid_opener(self) -> bool {
        self.opener.is_none_or(|duration| {
            self.attack.is_some()
                && self.returning.is_none()
                && crate::stage::frames(duration).is_ok_and(|frames| frames > 0)
        })
    }

    pub(crate) fn valid_hunter(self) -> bool {
        let Some(base) = self.hunter else {
            return self.hunter_skill.is_none();
        };
        self.opener == Some(base.attack_opener)
            && self.playback.is_some()
            && self.projectile_required
            && self.projectile_speed.is_some()
            && self.returning.is_none()
            && (self.hunter_skill.is_none()
                || self.skill_attack.is_some()
                    && self.skill_playback.is_some()
                    && self.skill_projectile_speed.is_some())
            && [Some(base), self.hunter_skill]
                .into_iter()
                .flatten()
                .all(|motion| {
                    crate::stage::frames(motion.attack_opener).is_ok()
                        && [motion.break_opener, motion.reload_opener]
                            .into_iter()
                            .all(|v| crate::stage::frames(v).is_ok_and(|n| n > 0))
                        && motion
                            .reload_playback
                            .valid(motion.reload_event.or(Some(0.)))
                })
    }

    pub(crate) fn valid_returning(self) -> bool {
        let Some(r) = self.returning else { return true };
        let valid_speed = |speed: f32| {
            let back = speed * r.speed_scale;
            back.is_finite() && back > 0.
        };
        self.projectile_required
            && self.projectile_speed.is_some_and(valid_speed)
            && self.projectile_arc.is_none()
            && r.life_time > 0.
            && crate::stage::frames(r.life_time).is_ok_and(|n| n > 0)
            && (0. ..r.life_time).contains(&r.delay)
            && r.strike_slot.is_none_or(|s| (1..=3).contains(&s))
            && r.additional_delay.is_none_or(|delay| {
                delay > 0.
                    && delay < r.life_time
                    && self.skill_attack.is_some()
                    && self.skill_projectile_speed.is_some_and(valid_speed)
                    && self.skill_projectile_arc.is_some()
            })
    }
}

fn profile(
    read: impl Fn(&str, &str) -> Result<Option<Vec<u8>>>,
    id: &str,
    source: Source,
) -> Result<Profile> {
    let mut result = Profile::default();
    let pack = format!("charpack/{}", source.pack);
    let Some(pack) = read(&pack, source.pack_sha)? else {
        return Ok(result);
    };
    if let Some(bytes) = read(&format!("chararts/{id}.ab"), source.art_sha)? {
        let bundle = dtnext_unityfs::open(&bytes)?;
        let prefab = dtnext_unityfs::open(&pack)?;
        let rule = PlaybackRule::combined(prefab.serialized_file()?);
        result = read_actions(bundle.serialized_file()?, id, &source, rule)?;
    }
    result.projectile_required = source.missiles.is_some();
    if let Some(missiles) = source.missiles
        && let Some(bytes) = read(
            MISSILES,
            "5fa12ff877f1b9805a47b284881edfaa9695c784617ea366f95b3d36b0e695c5",
        )?
    {
        let bundle = dtnext_unityfs::open(&bytes)?;
        let objects = dtnext_unityfs::objects(bundle.serialized_file()?, 114)?;
        let projectile = |i: usize| {
            let object = objects.get(i)?;
            let number = |offset: usize| {
                Some(f32::from_le_bytes(
                    object.get(offset..offset + 4)?.try_into().ok()?,
                ))
            };
            let speed = number(missiles.speed_offset)?;
            let arc = match missiles.arc_offsets {
                Some((height, threshold)) => Some(Arc::new(number(height)?, number(threshold)?)?),
                None => None,
            };
            (speed.is_finite() && speed > 0.).then_some(Projectile { speed, arc })
        };
        let normal = projectile(missiles.normal);
        let active = projectile(missiles.active);
        result.projectile_speed = normal.map(|p| p.speed);
        result.projectile_arc = normal.and_then(|p| p.arc);
        result.skill_projectile_speed = active.map(|p| p.speed);
        result.skill_projectile_arc = active.and_then(|p| p.arc);
    }
    Ok(result)
}

fn read_actions(
    file: &[u8],
    id: &str,
    source: &Source,
    rule: Option<PlaybackRule>,
) -> Result<Profile> {
    let key = format!("{id}.skel");
    let mut offsets = source.event_tables.into_iter();
    let mut views = Vec::new();
    for object in dtnext_unityfs::objects(file, 49)? {
        let name = field(object).context("缺少动作表名称")?;
        if name != key.as_bytes() {
            continue;
        }
        let data = object
            .get(4 + name.len().next_multiple_of(4)..)
            .and_then(field)
            .context("动作表长度错误")?;
        let offset = offsets.next().context("动作表多于已核对的战斗方向")?;
        views.push(events::decode(data, offset).context("无法读取动作时序")?);
    }
    ensure!(offsets.len() == 0, "动作表缺少已核对的战斗方向");
    let mut profile = Profile {
        start: common(&views, |clips| once(&clips.get("Start")?.start)),
        attack: attack(&views, source.attack),
        ..Profile::default()
    };
    {
        profile.skill_start = common(&views, |clips| {
            let clip = clips.get(source.begin?)?;
            clip.attack.is_empty().then_some(clip.duration)
        });
        profile.skill_attack = attack(&views, source.active);
    }
    if let Some(rule) = rule {
        profile.playback = profile
            .attack
            .and_then(|_| rule.bind(&views, source.attack));
        profile.skill_playback = profile
            .skill_attack
            .and_then(|_| rule.bind(&views, source.active));
    }
    Ok(profile)
}

fn field(object: &[u8]) -> Option<&[u8]> {
    let (size, rest) = object.split_at_checked(4)?;
    let length = u32::from_le_bytes(size.try_into().ok()?) as usize;
    rest.get(..length)
}

fn once(events: &[f32]) -> Option<f32> {
    match events {
        [time] => Some(*time),
        _ => None,
    }
}

fn attack(views: &[Clips<'_>], keys: &[&str]) -> Option<f32> {
    shared_attack(views, keys, once)
}

// EasyToStartAbility 只订阅到第一个事件。复合控制器可能重复等待，仍单独核对。
fn first_attack(views: &[Clips<'_>], keys: &[&str]) -> Option<f32> {
    shared_attack(views, keys, |events| events.first().copied())
}

fn shared_attack(
    views: &[Clips<'_>],
    keys: &[&str],
    select: fn(&[f32]) -> Option<f32>,
) -> Option<f32> {
    let (first, variants) = keys.split_first()?;
    let t = common(views, |clips| select(&clips.get(*first)?.attack))?;
    // 向下动作可能只存在于一个视角，所有已绑定朝向须给出相同出手点。
    for key in variants {
        let mut matching = views.iter().filter_map(|clips| clips.get(*key)).peekable();
        matching.peek()?;
        if !matching.all(|clip| select(&clip.attack) == Some(t)) {
            return None;
        }
    }
    Some(t)
}

fn common(views: &[Clips<'_>], get: impl Fn(&Clips<'_>) -> Option<f32>) -> Option<f32> {
    let (first, rest) = views.split_first()?;
    let t = get(first)?;
    rest.iter().all(|clips| get(clips) == Some(t)).then_some(t)
}
