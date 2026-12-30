use super::{Catalog, MODEL, OperatorPool, Package, bundles::Bundles, read_file, sha256};
use crate::roster::timing::{self, Binding};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const FORMAT: &str = "dtnext-action-timings-v7";
type Profiles = BTreeMap<String, Binding>;
type Skipped = BTreeMap<String, String>;
type Enemies = BTreeMap<String, timing::enemy::Binding>;

#[derive(Default, serde::Serialize, Deserialize)]
pub(crate) struct Library {
    pub profiles: Profiles,
    pub skipped: Skipped,
    pub enemies: Enemies,
    pub enemy_gaps: Skipped,
}

fn enemy_ids(pkg: &Package) -> Result<BTreeSet<String>> {
    let mut ids = BTreeSet::new();
    for id in pkg
        .keys("enemy_database", "Enemies")
        .context("missing_enemy_database")?
    {
        let rows = pkg
            .list("enemy_database", "Enemies", &id)
            .context("missing_enemy_level")?;
        for item in rows.records() {
            if let Some(key) = item
                .table("EnemyData")
                .and_then(|row| row.table("PrefabKey"))
                .filter(|k| k.bool("MDefined") == Some(true))
                .and_then(|k| k.nonempty_str("MValue"))
            {
                ids.insert(key.to_owned());
            }
        }
        ids.insert(id);
    }
    Ok(ids)
}

#[derive(Clone, Copy)]
pub enum MotionSource<'a> {
    Selected,
    All,
    Index(&'a Path),
}

#[derive(Deserialize)]
struct Index {
    format: String,
    model: String,
    release: String,
    package: String,
    #[serde(flatten)]
    library: Library,
    digest: String,
}

fn checksum(release: &str, pkg: &Package, library: &Library) -> Result<String> {
    Ok(sha256(&serde_json::to_vec(&(
        FORMAT,
        MODEL,
        release,
        &pkg.content_hash,
        library,
    ))?))
}

fn valid_arc(arc: Option<timing::Arc>, speed: Option<f32>) -> bool {
    arc.is_none_or(|p| {
        speed.is_some()
            && p.raise_height.is_finite()
            && p.raise_height >= 0.
            && p.no_raise_height_threshold.is_finite()
            && p.no_raise_height_threshold >= 0.
    })
}

impl Index {
    fn open(path: &Path, pkg: &Package, release: &str) -> Result<Library> {
        let table: Self = serde_json::from_slice(&read_file(path, 8 * 1024 * 1024)?)?;
        ensure!(
            table.format == FORMAT
                && table.model == MODEL
                && table.release == release
                && table.package == pkg.content_hash,
            "动作时标索引与发布、内容包或模型不符"
        );
        ensure!(
            table.digest == checksum(release, pkg, &table.library)?,
            "动作时标索引摘要不符"
        );
        let lib = table.library;
        for (id, b) in &lib.profiles {
            let t = b.profile;
            ensure!(
                !lib.skipped.contains_key(id)
                    && pkg.character_or_patch(id).is_some()
                    && (t.attack.is_some()
                        || (t
                            .doll
                            .is_some_and(|d| d.opener.is_some() && d.attack.is_some())
                            && pkg
                                .character_or_patch(id)
                                .is_some_and(crate::roster::doll::hologram)))
                    && [t.start, t.attack, t.skill_start, t.skill_attack]
                        .into_iter()
                        .flatten()
                        .all(|v| v.is_finite() && v >= 0.)
                    && [t.projectile_speed, t.skill_projectile_speed]
                        .into_iter()
                        .flatten()
                        .all(|v| v.is_finite() && v > 0.)
                    && t.playback.is_none_or(|p| p.valid(t.attack))
                    && t.skill_playback.is_none_or(|p| p.valid(t.skill_attack))
                    && valid_arc(t.projectile_arc, t.projectile_speed)
                    && valid_arc(t.skill_projectile_arc, t.skill_projectile_speed)
                    && t.valid_returning()
                    && t.valid_opener()
                    && t.valid_ordinary_slots()
                    && t.valid_hunter()
                    && t.doll.is_none_or(|d| d.valid()
                        && pkg
                            .character_or_patch(id)
                            .and_then(|r| r.str("SubProfessionId"))
                            == Some("dollkeeper"))
                    && b.slot.is_none_or(|slot| (1..=3).contains(&slot))
                    && (b.slots.is_empty()
                        || (t.skill_attack.is_some()
                            && b.slot.is_some_and(|first| {
                                b.slots.is_sorted_by(|a, b| a < b)
                                    && b.slots.iter().all(|&v| v > first && v <= 3)
                            }))),
                "动作时标索引无效 {id}"
            );
        }
        let ids = enemy_ids(pkg)?;
        for (id, b) in &lib.enemies {
            ensure!(
                ids.contains(id)
                    && (lib.enemy_gaps.contains_key(id)
                        == (b.ranged.is_none() && b.melee.is_none()))
                    && b.steering
                        .is_none_or(|p| [p.factor, p.max_force, p.half_width]
                            .iter()
                            .all(|v| v.is_finite() && *v > 0.))
                    && b.hitbox.is_none_or(|h| h.x == 0.
                        && h.y == 0.
                        && h.radius.is_finite()
                        && h.radius > 0.)
                    && b.bomb.is_none_or(|p| [
                        p.duration,
                        p.speed,
                        p.falling_time,
                        p.falling_speed
                    ]
                    .into_iter()
                    .all(|v| v.is_finite() && v > 0.)
                        && (0.0..=p.duration).contains(&p.release))
                    && b.start.is_none_or(|v| v.is_finite() && v >= 0.)
                    && b.delay_to_born.is_none_or(|v| v.is_finite() && v >= 0.)
                    && (b.ranged.is_some()
                        || b.melee.is_some()
                        || b.hitbox.is_some()
                        || b.steering.is_some()
                        || b.bomb.is_some()
                        || b.start.is_some()
                        || b.delay_to_born.is_some_and(|n| n > 0.))
                    && [b.melee, b.ranged]
                        .into_iter()
                        .flatten()
                        .all(|a| a.attack.is_finite()
                            && a.attack >= 0.
                            && a.playback.is_none_or(|p| p.valid(Some(a.attack)))
                            && valid_arc(a.projectile_arc, a.projectile_speed)
                            && a.projectile_speed
                                .is_none_or(|v| a.projectile_required && v.is_finite() && v > 0.)),
                "敌方动作时标索引无效 {id}"
            );
        }
        ensure!(
            ids.iter()
                .all(|id| lib.enemies.contains_key(id) || lib.enemy_gaps.contains_key(id))
                && lib.enemy_gaps.keys().all(|id| ids.contains(id)),
            "敌方动作时标索引缺少登记"
        );
        Ok(lib)
    }
}

impl Catalog {
    pub fn motion_index(&self) -> Result<Value> {
        let Library {
            profiles,
            skipped,
            enemies,
            enemy_gaps,
        } = &self.motions;
        let mut enemy_reasons = BTreeMap::new();
        for code in enemy_gaps.values() {
            *enemy_reasons.entry(code).or_insert(0usize) += 1;
        }
        let attacks = enemies
            .values()
            .filter(|b| b.ranged.is_some() || b.melee.is_some())
            .count();
        let missiles = enemies
            .values()
            .flat_map(|b| [b.ranged, b.melee].into_iter().flatten())
            .filter(|t| t.projectile_required)
            .collect::<Vec<_>>();
        let mut reasons = BTreeMap::new();
        for code in skipped.values() {
            *reasons.entry(code).or_insert(0usize) += 1;
        }
        Ok(json!({
            "format":FORMAT,"model":MODEL,"client_version":self.client_version,"version":self.version,
            "release":self.release,"package":self.pkg.content_hash,"client_verified":false,
            "profiles":profiles,"skipped":skipped,"enemies":enemies,"enemy_gaps":enemy_gaps,
            "enemy_counts":{"examined":attacks+enemy_gaps.len(),"attack":attacks,
                "bomb":enemies.values().filter(|b|b.bomb.is_some()).count(),
                "playback":enemies.values().filter(|b|[b.melee,b.ranged].into_iter().flatten().any(|a|a.playback.is_some())).count(),
                "steering":enemies.values().filter(|b|b.steering.is_some()).count(),
                "circle_hitbox":enemies.values().filter(|b|b.hitbox.is_some()).count(),
                "reservation":enemies.values().filter(|b|b.delay_to_born.is_some_and(|n|n>0.)).count(),
                "ranged":enemies.values().filter(|b|b.ranged.is_some()).count(),
                "melee":enemies.values().filter(|b|b.melee.is_some()).count(),
                "start":enemies.values().filter(|b|b.start.is_some()).count(),
                "paracurve":missiles.iter().filter(|b|b.projectile_arc.is_some()).count(),
                "projectile_required":missiles.len(),"projectile_speed":missiles.iter().filter(|b|b.projectile_speed.is_some()).count(),
                "skipped":enemy_reasons},
            "counts":{
                "examined":profiles.len()+skipped.len(),"attack":profiles.values().filter(|b|b.profile.attack.is_some()).count(),
                "playback":profiles.values().filter(|b|b.profile.playback.is_some()).count(),
                "skill_playback":profiles.values().filter(|b|b.profile.skill_playback.is_some()).count(),
                "start":profiles.values().filter(|b|b.profile.start.is_some()).count(),
                "skill_attack":profiles.values().filter(|b|b.profile.skill_attack.is_some()).count(),
                "substitute":profiles.values().filter(|b|b.profile.doll.is_some()).count(),
                "projectile_required":profiles.values().filter(|b|b.profile.projectile_required).count(),
                "paracurve":profiles.values().filter(|b|b.profile.projectile_arc.is_some()).count(),
                "projectile_speed":profiles.values().filter(|b|b.profile.projectile_speed.is_some()).count(),
                "skipped":reasons,
            },
            "digest":checksum(&self.release,&self.pkg,&self.motions)?,
            "scope":"对应发布默认外观两个方向的原速动作事件秒数及部分主弹体速度。slot 从 1 起，null 表示无专用技能动作。slots 列出经分别核对后共用该专用动作与弹体的其他槽位。doll 的 switch_out、switch_in、return_out、return_in 为两次转场各段原长，arrival 为替身登场段内的出手偏移，均为秒。本体只显示范围时 attack 可为空，替身普攻时标放在 doll 中。opener 与 doll.opener 分别为本体和替身连续普攻首次起手的附加时长。ordinary_slots 按低位到高位标记可复用普攻的已识别技能槽位。returning 的 strike_slot 复用普攻时标，additional_delay 为同次第二枚弹体的发射间隔。playback 记录动作原长、缩放上限和冷却清零条件。敌方按预制体区分射击和近战，弹体数按动作统计。delay_to_born 用于预约观测，start 为相对出生的动作时点。hitbox 仅含无偏移的启用圆形根碰撞体。steering 取根对象启用移动组件的转向系数、最大转向力及身体半宽。缺失攻击时标的预制体也可提供移动参数、受击半径或出生时点。缩放、取消、弹道和伤害时点仍需同局核对。"
        }))
    }
}

pub(super) fn load(
    pkg: &Package,
    bundles: &Bundles<'_>,
    roster: &OperatorPool,
    release: &str,
    source: MotionSource<'_>,
) -> Result<Library> {
    if let MotionSource::Index(path) = source {
        return Index::open(path, pkg, release);
    }
    let mut found = timing::library(pkg, |name, stamp| bundles.motion(name, Some(stamp)))?;
    let mut gaps = Skipped::new();
    let mut packs: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for path in bundles.named.keys() {
        if let Some((id, _)) = path
            .strip_prefix("charpack/")
            .and_then(|s| s.split_once('.'))
        {
            packs.entry(id).or_default().push(path);
        }
    }
    let ids: BTreeSet<String> = match source {
        MotionSource::All => {
            let mut all = pkg
                .keys("character_table", "Characters")
                .context("missing_character_table")?
                .into_iter()
                .filter(|id| id.starts_with("char_"))
                .collect::<BTreeSet<_>>();
            all.extend(
                pkg.keys("char_patch_table", "PatchChars")
                    .context("missing_patch_table")?
                    .into_iter()
                    .filter(|id| id.starts_with("char_")),
            );
            all
        }
        MotionSource::Selected if !roster.max_base && !roster.maxed => {
            roster.ops.iter().map(|op| op.member.id.clone()).collect()
        }
        _ => {
            return Ok(Library {
                profiles: found,
                skipped: gaps,
                ..Library::default()
            });
        }
    };
    let mut speeds = bundles
        .motion(timing::MISSILES, None)?
        .as_deref()
        .map(timing::projectiles)
        .unwrap_or_default();
    if let Some(bytes) = bundles.motion(timing::SKILLS, None)? {
        speeds.bind_skills(pkg, &bytes);
    }
    for id in ids {
        if found.contains_key(&id) {
            continue;
        }
        let Some(names) = packs.get(id.as_str()) else {
            gaps.insert(id, "missing_pack".into());
            continue;
        };
        let [pack] = names.as_slice() else {
            gaps.insert(id, "ambiguous_pack".into());
            continue;
        };
        let Some(pack) = bundles.motion(pack, None)? else {
            gaps.insert(id, "pack_not_installed_or_mismatched".into());
            continue;
        };
        let Some(art) = bundles.motion(&format!("chararts/{id}.ab"), None)? else {
            gaps.insert(id, "art_not_installed_or_mismatched".into());
            continue;
        };
        let branch = pkg
            .character_or_patch(&id)
            .and_then(|r| r.str("SubProfessionId"));
        match timing::ordinary(&pack, &art, &id, branch, &speeds) {
            Ok(binding) => {
                found.insert(id, binding);
            }
            Err(reason) => {
                gaps.insert(id, reason.to_owned());
            }
        }
    }
    let (enemies, enemy_gaps) = if matches!(source, MotionSource::All) {
        timing::enemy::extract(bundles, &enemy_ids(pkg)?, &speeds)?
    } else {
        Default::default()
    };
    Ok(Library {
        profiles: found,
        skipped: gaps,
        enemies,
        enemy_gaps,
    })
}
