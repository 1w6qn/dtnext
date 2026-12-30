mod bomb;
mod modes;
mod prefab;

use super::{Arc, Projectiles, standard::Scene};
use crate::source::Bundles;
use anyhow::Result;
use prefab::Prefab;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Attack {
    pub attack: f32,
    pub playback: Option<super::Playback>,
    pub projectile_speed: Option<f32>,
    pub projectile_arc: Option<Arc>,
    pub projectile_required: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Hitbox {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Steering {
    pub factor: f32,
    pub max_force: f32,
    pub half_width: f32,
    pub custom: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Bomb {
    pub release: f32,
    pub duration: f32,
    pub speed: f32,
    pub falling_time: f32,
    pub falling_speed: f32,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    pub melee: Option<Attack>,
    pub ranged: Option<Attack>,
    pub start: Option<f32>,
    pub delay_to_born: Option<f32>,
    pub only_delay_on_tile_start: bool,
    pub hitbox: Option<Hitbox>,
    pub steering: Option<Steering>,
    pub bomb: Option<Bomb>,
}

type Prefabs = BTreeMap<String, (Binding, Result<Prefab, &'static str>)>;
type Profiles = BTreeMap<String, Binding>;
type Skipped = BTreeMap<String, String>;

fn collect(file: &[u8], ids: &BTreeSet<String>, speeds: &Projectiles, prefabs: &mut Prefabs) {
    let Some(assets) = Scene::assets(file) else {
        return;
    };
    let roots = assets.into_iter().filter_map(|(path, root)| {
        let id = path
            .strip_prefix("dyn/battle/prefabs/enemies/")?
            .strip_suffix(".prefab")?;
        ids.contains(id).then_some((id, root))
    });
    let mut roots = roots.peekable();
    if roots.peek().is_none() {
        return;
    }
    let scene = Scene::linked(file, prefab::FIELDS);
    for (id, root) in roots {
        prefabs
            .entry(id.to_owned())
            .and_modify(|value| *value = (Binding::default(), Err("ambiguous_prefab")))
            .or_insert_with(|| {
                let mut base = Binding::default();
                let model = scene
                    .as_ref()
                    .ok_or("prefab_scene")
                    .and_then(|scene| Prefab::read(scene, id, root, speeds, &mut base));
                (base, model)
            });
    }
}

pub(crate) fn extract(
    bundles: &Bundles<'_>,
    ids: &BTreeSet<String>,
    speeds: &Projectiles,
) -> Result<(Profiles, Skipped)> {
    let mut profiles = Profiles::new();
    let mut gaps = Skipped::new();
    if ids.is_empty() {
        return Ok((profiles, gaps));
    }
    let mut prefabs = Prefabs::new();
    for name in bundles
        .named
        .keys()
        .filter(|s| s.starts_with("battle/enm_pfb_"))
    {
        if let Some(data) = bundles.motion(name, None)?
            && let Ok(bundle) = dtnext_unityfs::open(&data)
            && let Ok(file) = bundle.serialized_file()
        {
            collect(file, ids, speeds, &mut prefabs);
        }
    }

    // 同名动作可能出现多次，先按依赖的 CAB 和对象编号分组，再读该对象引用的事件表。
    let mut by_archive = BTreeMap::<String, Vec<_>>::new();
    for id in ids {
        let Some((_, model)) = prefabs.get(id) else {
            gaps.insert(id.clone(), "missing_prefab".into());
            continue;
        };
        match model {
            Ok(prefab) => {
                by_archive
                    .entry(prefab.archive.clone())
                    .or_default()
                    .push((id, prefab));
            }
            Err(reason) => {
                gaps.insert(id.clone(), (*reason).to_owned());
            }
        }
    }
    let mut seen = BTreeSet::new();
    for name in bundles
        .named
        .keys()
        .filter(|s| !by_archive.is_empty() && s.starts_with("refs/arts/enm_art_"))
    {
        let Some(data) = bundles.motion(name, None)? else {
            continue;
        };
        let Ok(bundle) = dtnext_unityfs::open(&data) else {
            continue;
        };
        for (archive, file) in bundle.files() {
            let Some(rows) = by_archive.get(archive) else {
                continue;
            };
            if !seen.insert(archive.to_owned()) {
                for &(id, _) in rows {
                    profiles.remove(id);
                    gaps.insert(id.clone(), "ambiguous_art".into());
                }
                continue;
            }
            let scene = Scene::linked(file, &["skeletonJSON"]);
            for &(id, prefab) in rows {
                match scene
                    .as_ref()
                    .ok_or("art_scene")
                    .and_then(|art| prefab.resolve(art))
                {
                    Ok(timing) => {
                        if timing.melee.is_none() && timing.ranged.is_none() {
                            gaps.insert(id.clone(), prefab.attack_gap.to_owned());
                        }
                        profiles.insert(id.clone(), timing);
                    }
                    Err(reason) => {
                        gaps.insert(id.clone(), reason.to_owned());
                    }
                }
            }
        }
    }
    for (archive, rows) in by_archive {
        if !seen.contains(&archive) {
            for (id, _) in rows {
                gaps.insert(id.clone(), "missing_art".into());
            }
        }
    }
    // 根节点的移动、碰撞和进场参数独立于普攻事件。
    for (id, (base, _)) in prefabs {
        if let Some(binding) = profiles.get_mut(&id) {
            binding.delay_to_born = base.delay_to_born;
            binding.only_delay_on_tile_start = base.only_delay_on_tile_start;
            binding.hitbox = base.hitbox;
            binding.steering = base.steering;
        } else if base.steering.is_some()
            || base.hitbox.is_some()
            || base.delay_to_born.is_some_and(|delay| delay > 0.)
        {
            profiles.insert(id, base);
        }
    }
    Ok((profiles, gaps))
}
