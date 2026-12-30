use super::{Effect, Enemy, FPS, Rules, frames};
use crate::roster::period;
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{Package, Record};
use std::collections::{BTreeMap, BTreeSet};

mod abilities;
mod dead_spawn;
mod drama;
mod evade;
pub(crate) use dead_spawn::{DeadSpawn, Fragment};
pub(crate) use evade::{Evade, EvadeTrigger};
mod dyegrd;
mod faction;
mod medic;
mod neutral;
mod originium;
mod protected;
mod spawning;
mod special;
pub(crate) use spawning::Spawning;
mod stationary;
pub(crate) mod tersia;
pub(crate) use drama::{Drama, Winter};
pub(crate) use dyegrd::Dyegrd;
pub(crate) use medic::{Medic, Singer};
pub(crate) use neutral::{MinerEngagement, NeutralRule, PatrolFilter, escort_marker};
pub(crate) use originium::{Originium, Storm};
pub(crate) use protected::IdentityCheck;
pub(crate) use tersia::{Orbit, Role as Tersia};

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub(crate) struct Abilities {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drama: Option<Drama>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evade: Option<Evade>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dead_spawn: Option<DeadSpawn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fragment: Option<Fragment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tersia: Option<Tersia>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub winter: Option<Winter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dyegrd: Option<Dyegrd>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub originium: Option<Originium>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub medic: Option<Medic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub miner_engagement: Option<MinerEngagement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity_check: Option<IdentityCheck>,
    pub revive: Option<Revive>,
    pub blast: Option<Blast>,
    pub seal: Option<Seal>,
    pub boom: Option<Boom>,
    pub invisible: bool,
    pub refraction: i32,
    pub shred: Option<Shred>,
    pub frost: Option<Frost>,
    pub bomb: Option<BombRun>,
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct BombRun {
    pub initial: u32,
    pub speed_scale: f32,
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Shred {
    Acid(i32),
    Rend(i32),
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Frost {
    pub radius: f32,
    pub speed_ratio: f32,
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Boom {
    pub delay: u32,
    pub radius: f32,
    pub scale: f32,
    pub cold: u32,
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Revive {
    pub duration: u32,
    pub attack: f32,
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Blast {
    pub initial: u32,
    pub cooldown: u32,
    pub priority: i32,
    pub duration: u32,
    pub speed: f32,
    pub scale: f32,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Seal {
    pub initial: u32,
    pub cooldown: u32,
    pub priority: i32,
    pub max_count: u32,
}

fn defined<'a>(r: Record<'a>, k: &str) -> Option<Record<'a>> {
    r.table(k)
        .filter(|f| f.bool("MDefined").unwrap_or_default())
}

pub(crate) fn skill<'a>(
    pkg: &'a Package,
    row: Record<'a>,
    id: &str,
    name: &str,
) -> Option<Record<'a>> {
    Definition::load(pkg, row, id)
        .ok()?
        .entry("Skills", "PrefabKey", name)
}

struct Definition<'a> {
    layers: Vec<Record<'a>>,
}

impl<'a> Definition<'a> {
    fn load(pkg: &'a Package, row: Record<'a>, id: &str) -> Result<Self> {
        Self::at_level(pkg, row, id, None)
    }

    fn at_level(pkg: &'a Package, row: Record<'a>, id: &str, level: Option<usize>) -> Result<Self> {
        let reference = row.records("EnemyDbRefs").find(|r| r.str("Id") == Some(id));
        let mut layers = Vec::new();
        ensure!(
            level.is_none() || reference.is_none(),
            "conflicting_rush_enemy_reference"
        );
        if reference.is_none() || reference.is_some_and(|r| r.bool("UseDb").unwrap_or_default()) {
            let target = match level {
                Some(level) => i64::try_from(level)?,
                None => reference.and_then(|r| r.i64("Level")).unwrap_or_default(),
            };
            let list = pkg
                .list("enemy_database", "Enemies", id)
                .context("missing_enemy_database_record")?;
            let mut levels = BTreeMap::new();
            for item in list.records() {
                let level = item.i64("Level").unwrap_or_default();
                if level <= target {
                    let data = item
                        .table("EnemyData")
                        .context("missing_enemy_level_data")?;
                    ensure!(
                        levels.insert(level, data).is_none(),
                        "duplicate_enemy_level"
                    );
                }
            }
            ensure!(
                levels.contains_key(&0) && levels.contains_key(&target),
                "missing_enemy_level"
            );
            layers.extend(levels.into_values());
        }
        if let Some(local) = reference.and_then(|r| r.table("OverwrittenData")) {
            layers.push(local)
        }
        ensure!(!layers.is_empty(), "missing_enemy_definition");
        Ok(Self { layers })
    }

    fn attribute(&self, key: &str) -> Option<Record<'a>> {
        self.layers
            .iter()
            .rev()
            .find_map(|r| defined(r.table("Attributes")?, key))
    }

    fn outer(&self, key: &str) -> Option<Record<'a>> {
        self.layers.iter().rev().find_map(|r| defined(*r, key))
    }

    fn int(&self, key: &str, default: i32) -> i32 {
        self.attribute(key)
            .map_or(default, |v| v.i64("MValue").unwrap_or_default() as i32)
    }

    fn float(&self, key: &str, default: f32) -> f32 {
        self.attribute(key)
            .map_or(default, |v| v.f32("MValue").unwrap_or_default())
    }

    fn outer_integer(&self, key: &str, default: i64) -> i64 {
        self.outer(key)
            .map_or(default, |v| v.i64("MValue").unwrap_or_default())
    }

    fn level_type(&self, book: Option<Record<'_>>) -> Option<i64> {
        // 少数图鉴地位和战斗定义不同。只有合并后的战斗数据未指定时才采用图鉴。
        match self.outer("LevelType") {
            Some(value) => value.i64("MValue"),
            None => book?.i64("EnemyLevel"),
        }
        .filter(|v| (0..=2).contains(v))
    }

    fn element_stat(&self, key: &str, default: f32) -> Result<f32> {
        let Some(field) = self.attribute(key) else {
            return Ok(default);
        };
        field
            .f32("MValue")
            .filter(|v| v.is_finite() && *v >= 0.)
            .with_context(|| format!("invalid_element_attribute:{key}"))
    }

    fn known_hostile(&self, book: Option<Record<'_>>, offensive: bool) -> Result<bool> {
        // 无害离场描述路线结算，不意味着该单位是友军。护送与变阵营需要单独的索敌和死亡规则。
        let description = self.outer("Description").and_then(|r| r.str("MValue"));
        let texts = description.into_iter().chain(
            book.into_iter()
                .flat_map(|r| r.records("AbilityList"))
                .filter_map(|r| r.str("Text")),
        );
        let mut targetable = false;
        for text in texts {
            if text.contains("友好单位")
                || text.starts_with("友方单位")
                || text.contains("协助我方作战")
                || text.contains("死亡时扣除目标生命")
                || text.contains("死亡时扣除关卡生命")
                || text.contains("会被敌人攻击")
                || text.contains("会受到敌人攻击")
            {
                bail!("protected_target")
            }
            targetable |= text.contains("会受我方攻击") || text.contains("会受到我方攻击");
        }
        if self
            .layers
            .iter()
            .flat_map(|r| r.records("TalentBlackboard"))
            .any(|v| {
                v.str("Key")
                    .is_some_and(|k| k.eq_ignore_ascii_case("dead.value"))
            })
        {
            bail!("protected_target")
        }
        Ok(book.is_some() && (offensive || targetable))
    }
}

impl Enemy {
    pub(crate) fn escort(&self) -> bool {
        self.civilian() && self.prefab.as_deref().is_some_and(escort_marker)
    }

    pub(crate) fn miner(&self) -> bool {
        self.civilian() && self.prefab.as_deref() == Some("enemy_3010_mcreep")
    }

    pub(crate) fn civilian(&self) -> bool {
        matches!(self.neutral, Some(NeutralRule::Civilian { .. }))
    }

    pub(crate) fn repeated_revival(&self) -> bool {
        self.civilian()
            && matches!(self.id.as_str(), protected::BELL | protected::CART)
            && self.abilities.revive.is_some()
    }

    pub(crate) fn identity_check(&self) -> Option<IdentityCheck> {
        self.abilities.identity_check
    }

    pub(super) fn load(
        pkg: &Package,
        row: Record<'_>,
        rules: &Rules,
        id: &str,
        level: Option<usize>,
        scale: f32,
        warnings: &mut BTreeSet<String>,
    ) -> Result<Enemy> {
        let fields = Definition::at_level(pkg, row, id, level)?;
        let dyegrd = Dyegrd::parse(pkg, id, &fields, row)?;
        let tersia = Tersia::parse(pkg, id, &fields, row)?;
        let amy = matches!(tersia, Some(Tersia::Amy { .. }));
        let queen = matches!(tersia, Some(Tersia::Queen { .. }));
        let reunion_actor = matches!(tersia, Some(Tersia::Lramiy { .. }));
        let reunion_partner = matches!(tersia, Some(Tersia::Lrssia { .. }));
        let dead_spawn = dead_spawn::parse(pkg, id, &fields)?;
        let fragment = dead_spawn::fragment(pkg, id, &fields)?;
        let drama = Drama::parse(pkg, id, &fields, row)?;
        let spawning = spawning::parse(pkg, id, &fields, scale, warnings)?;
        let anchored = matches!(spawning, Some(Spawning::Tree | Spawning::DiscardedShell));
        let protected = protected::classify(pkg, id, &fields)?;
        let neutral = if protected.revive.is_some() {
            Some(NeutralRule::Civilian { penalty: 0 })
        } else {
            neutral::load(pkg, id, &fields)?
        };
        let civilian = matches!(neutral, Some(NeutralRule::Civilian { .. }));
        let miner = civilian
            && fields.outer("PrefabKey").and_then(|v| v.str("MValue")) == Some("enemy_3010_mcreep");
        let caster = civilian && id == "enemy_3002_ftrtal";
        let resident = protected.identity_check.is_some();
        let patrol = matches!(neutral, Some(NeutralRule::MinerEngagement(_)));
        let special = faction::classify(pkg, id, &fields, row)?;
        let blocked_melee = special.as_ref().is_some_and(|role| role.blocked_melee);
        let stationary = stationary::classify(pkg, id, &fields)?;
        if let Some(role) = &stationary {
            warnings.extend(role.gaps.iter().map(|g| format!("enemy:{id}:{g}")));
        }
        let identified = faction::identified_hostile(pkg, id, &fields);
        let blocked_attack = if identified
            && matches!(id, "enemy_1096_ccwitch" | "enemy_1096_ccwitch_2")
        {
            Some(super::BlockedAttack {
                defense_bonus: fields.talent("Def.def").context("missing_block_defense")? as i32,
                scale: fields
                    .talent("combat.attack@ccwitch_rage_attack.atk_scale")
                    .context("missing_block_attack")?,
            })
        } else {
            None
        };
        if let Some(role) = &special {
            warnings.extend(role.gaps.iter().map(|g| format!("enemy:{id}:{g}")));
        }
        let book = fields.handbook(pkg, id);
        let damage = book.and_then(|r| r.list("DamageType"));
        let damage_type = damage
            .and_then(|d| d.i64(0))
            .and_then(|i| pkg.enum_name("enum__Torappu_EnemyHandBookDamageType", i));
        let medic = Medic::parse(pkg, id, &fields, damage_type)?;
        let atk = fields.int("Atk", 0);
        let mut aspd = fields.float("AttackSpeed", 100.);
        let base = fields.float("BaseAttackTime", 1.);
        let method = fields.outer_integer("ApplyWay", 1);
        let attacks = fragment.is_none()
            && tersia.is_none()
            && dyegrd.is_none()
            && drama.is_none()
            && !civilian
            && !resident
            && special.is_none()
            && stationary.as_ref().is_none_or(|p| p.attacks)
            && (method != 0 || patrol)
            && damage_type != Some("NO_DAMAGE")
            && atk > 0
            && aspd > 0.
            && base > 0.;
        let known_allegiance = fragment.is_some()
            || tersia.is_some()
            || dyegrd.is_some()
            || drama.is_some()
            || medic.is_some()
            || spawning.is_some()
            || civilian
            || resident
            || special.is_some()
            || stationary.is_some()
            || fields.known_hostile(
                book,
                attacks
                    && matches!(fields.outer_integer("ApplyWay", 0), 1..=3)
                    && matches!(damage_type, Some("PHYSIC" | "MAGIC"))
                    && damage.is_some_and(|types| types.len() == 1),
            )?
            || identified;
        let life = fields
            .outer("LifePointReduce")
            .map(|v| {
                let value = v.i64("MValue").context("invalid_life_point_reduce")?;
                i32::try_from(value).context("invalid_life_point_reduce")
            })
            .transpose()?
            // EnemyDatabase.GetComputedEnemyData 先给基础实例 1 点扣减，再应用所有 MDefined 层。
            .or_else(|| {
                (pkg.release.as_ref()?.client_version.as_deref() == Some("2.8.01")).then_some(1)
            });
        let not_count = match fields.outer("NotCountInTotal") {
            Some(v) => v.bool("MValue").context("invalid_not_count_in_total")?,
            None => false,
        };
        let mut abilities = fields.abilities(pkg, book, damage_type, neutral, spawning);
        if let Some(medic) = medic {
            medic.bind(book, &mut abilities);
        }
        originium::bind(pkg, id, &fields, book, &mut abilities);
        protected.bind(&mut abilities);
        abilities.special.invisible |= special.as_ref().is_some_and(|role| role.invisible);
        abilities.bind_fragments(dead_spawn, fragment, book);
        abilities.special.tersia = tersia;
        if let Some(role) = tersia {
            let gaps = &mut abilities.gaps;
            role.bind_gaps(gaps);
            match role {
                Tersia::Lramiy { .. } => {
                    gaps.insert("reunion_heal_and_capture_interrupt_unverified".into());
                }
                Tersia::Lrssia {
                    revive_duration, ..
                } => {
                    abilities.special.revive = Some(Revive {
                        duration: revive_duration,
                        attack: 0.,
                    });
                    gaps.insert("reunion_shield_collision_and_rebirth_unverified".into());
                }
                Tersia::Queen { .. } => {
                    gaps.insert("tersia_push_motion_unverified".into());
                    gaps.insert("tersia_contact_and_transition_timing_unverified".into());
                }
                Tersia::Amy { .. } => {
                    gaps.insert("tersia_amy_effect_and_retirement_unverified".into());
                }
                Tersia::Assassin { blink, .. } => {
                    if blink.is_some() {
                        gaps.insert("tersia_blink_below_half_when_other_damage_unmodeled".into());
                    }
                }
            }
            if !reunion_actor && !reunion_partner {
                gaps.insert("tersia_wave_release_timing_unverified".into());
            }
        }
        abilities.special.dyegrd = dyegrd;
        if dyegrd.is_some() {
            for key in [
                "talent_not_simulated:DelayBloodDot.delay_duration",
                "talent_not_simulated:DelayBloodDot.hp_ratio",
                "skill_not_simulated:AOE",
            ] {
                abilities.gaps.remove(key);
            }
            abilities
                .gaps
                .insert("dyegrd_skill_priority_cooldown_and_cast_interrupt_unverified".into());
            abilities
                .gaps
                .insert("dyegrd_fog_exist_and_miner_shadow_rules_not_simulated".into());
        }
        if let Some(scene) = drama {
            abilities.bind_drama(scene);
        }
        let level_type = fields.level_type(book);
        if abilities.required_block > 1 {
            warnings.insert("handbook_block_inference".into());
        }
        warnings.extend(abilities.gaps.iter().map(|gap| format!("enemy:{id}:{gap}")));
        let volume = fields.int("BlockVolume", -1);
        let block = if volume < 0 {
            fields.int("BlockCnt", 1)
        } else {
            volume
        };
        let mut out = Enemy {
            id: id.into(),
            hp: fields.int("MaxHp", 0),
            attack: if attacks
                || reunion_actor
                || reunion_partner
                || queen
                || blocked_melee
                || dyegrd.is_some()
                || miner
                || caster
                || medic.is_some()
                || matches!(drama, Some(Drama::Frost { .. } | Drama::Talulah { .. }))
            {
                atk
            } else {
                0
            },
            defense: fields.int("Def_", 0),
            res: fields.float("MagicResistance", 0.).round() as i32,
            level_type,
            // PRTS 属性 31 抵抗爆发造成的元素伤害，32 抵抗爆发前积累的元素损伤。
            element_resistance: fields.element_stat("EpDamageResistance", 0.)?.min(100.),
            damage_resistance: fields.element_stat("EpResistance", 0.)?.min(100.),
            ep_recovery: fields.element_stat("EpBreakRecoverSpeed", 1.)?,
            element_immune: (civilian && !miner)
                || resident
                || abilities.element_immune
                || special.as_ref().is_some_and(|r| r.element_immune)
                || stationary.as_ref().is_some_and(|p| p.element_immune),
            interval: FPS,
            base_attack_time: base,
            attack_speed: aspd,
            speed: fields.float("MoveSpeed", 1.),
            radius: if blocked_melee {
                0.
            } else if let Some(Medic::Mephi { radius, .. }) = medic {
                radius
            } else if patrol {
                fields
                    .outer("RangeRadius")
                    .and_then(|r| r.f32("MValue"))
                    .context("missing_miner_patrol_range")?
                    .max(0.)
            } else {
                fields.radius()
            },
            block: if let Some(NeutralRule::Guard { block, .. }) = neutral {
                block
            } else if block <= 0 || block > 16 {
                u8::MAX
            } else {
                block as u8
            },
            life,
            not_count,
            known_allegiance: known_allegiance || abilities.special.originium.is_some(),
            prefab: fields
                .outer("PrefabKey")
                .and_then(|v| v.nonempty_str("MValue"))
                .map(String::from),
            motion: None,
            neutral,
            blocked_attack,
            effect: if blocked_melee {
                Effect::Physical
            } else if matches!(medic, Some(Medic::Mephi { .. })) {
                Effect::Heal
            } else if caster
                || matches!(medic, Some(Medic::Singer(_)))
                || blocked_attack.is_some()
                || (!miner && damage_type == Some("MAGIC"))
            {
                Effect::Arts
            } else {
                Effect::Physical
            },
            regeneration: fields.float("HpRecoveryPerSec", 0.),
            mass: fields.int("MassLevel", 0),
            taunt: fields.int("TauntLevel", 0) - i32::from(reunion_actor)
                + i32::from(matches!(spawning, Some(Spawning::Tree)))
                - i32::from(miner),
            required_block: abilities.required_block,
            targets: stationary
                .as_ref()
                .and_then(|p| p.targets)
                .unwrap_or(abilities.targets),
            cross_splash: abilities.cross_splash,
            square_splash: abilities.square_splash,
            unblockable: reunion_actor
                || fragment.is_some()
                || amy
                || queen
                || dyegrd.is_some()
                || matches!(drama, Some(Drama::Talulah { .. } | Drama::Priestess { .. }))
                || civilian
                || anchored
                || abilities.unblockable
                || stationary.as_ref().is_some_and(|p| p.unblockable)
                || special.as_ref().is_some_and(|f| f.unblockable),
            spawning,
            rooted: anchored
                || ((amy || reunion_partner) && fields.float("MoveSpeed", 1.) == 0.)
                || matches!(spawning, Some(Spawning::Synut { .. }))
                || stationary.is_some()
                || special.as_ref().is_some_and(|f| f.rooted),
            can_exit: !matches!(drama, Some(Drama::Priestess { .. }))
                && !anchored
                && !protected.cannot_exit
                && !matches!(
                    spawning,
                    Some(Spawning::Synut { .. } | Spawning::Drone { .. })
                )
                && stationary.as_ref().is_none_or(|p| p.can_exit)
                && special.as_ref().is_none_or(|f| f.can_exit),
            immortal: queen || special.as_ref().is_some_and(|f| f.immortal),
            one_per_hit: fragment.is_some() || special.as_ref().is_some_and(|f| f.one_per_hit),
            immune_damage: amy
                || reunion_actor
                || resident
                || stationary.as_ref().is_some_and(|p| p.immune_damage)
                || special.as_ref().is_some_and(|f| f.immune_damage),
            untargetable: amy
                || civilian
                || resident
                || stationary.as_ref().is_some_and(|p| p.untargetable)
                || special.as_ref().is_some_and(|f| f.untargetable),
            airborne: abilities.airborne,
            stun_immune: abilities.stun_immune,
            silence_immune: fields
                .attribute("SilenceImmune")
                .and_then(|v| v.bool("MValue")),
            status_resist: abilities.status_resist,
            lowest_defense_first: abilities.lowest_defense_first,
            abilities: abilities.special,
        };
        rules.adjust(&mut out, &mut aspd, level_type.unwrap_or(-1), warnings)?;
        if out.abilities.refraction != 0 {
            out.res = out
                .res
                .saturating_add(out.abilities.refraction)
                .clamp(0, 100);
        }
        if attacks || blocked_melee || miner || caster || medic.is_some() || dyegrd.is_some() {
            ensure!(aspd.is_finite(), "invalid_attack_speed");
            out.attack_speed = aspd;
            out.interval = period(base, aspd.max(20.))?;
        }
        out.scale_and_validate(scale)?;
        Ok(out)
    }

    fn scale_and_validate(&mut self, scale: f32) -> Result<()> {
        if let Some(Originium::Carrier { speed_delta, .. }) = &mut self.abilities.originium {
            *speed_delta *= scale;
        }
        self.speed = if self.speed > 0. {
            self.speed.max(0.1) * scale
        } else {
            self.speed * scale
        };
        ensure!(
            self.speed.is_finite()
                && ((0.001..=100.0).contains(&self.speed) || self.speed == 0. && self.rooted),
            "stationary_or_invalid_enemy"
        );
        ensure!(
            (1..=1_000_000_000).contains(&self.hp)
                && (0..=10_000_000).contains(&self.attack)
                && self.radius.is_finite()
                && (0.0..=1024.0).contains(&self.radius)
                && self.life.is_none_or(|life| life >= 0),
            "invalid_enemy_stats"
        );
        Ok(())
    }
}
