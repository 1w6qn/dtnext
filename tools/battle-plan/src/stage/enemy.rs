use super::{Effect, Enemy, FPS, Rules};
use crate::roster::period;
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{Package, Record};
use std::collections::{BTreeMap, BTreeSet};

fn defined<'a>(r: Record<'a>, k: &str) -> Option<Record<'a>> {
    r.table(k)
        .filter(|f| f.bool("MDefined").unwrap_or_default())
}

struct Definition<'a> {
    layers: Vec<Record<'a>>,
}

impl<'a> Definition<'a> {
    fn load(pkg: &'a Package, row: Record<'a>, id: &str) -> Result<Self> {
        let reference = row.records("EnemyDbRefs").find(|r| r.str("Id") == Some(id));
        let mut layers = Vec::new();
        if reference.is_none() || reference.is_some_and(|r| r.bool("UseDb").unwrap_or_default()) {
            let target = reference.and_then(|r| r.i64("Level")).unwrap_or_default();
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
}

// 只采信图鉴中完整的无条件阻挡描述，避免截取带条件的能力文本。
fn required_block(book: Option<Record<'_>>, warnings: &mut BTreeSet<String>) -> u8 {
    let mut required_block = 1u8;
    if let Some(entry) = book {
        for a in entry.records("AbilityList") {
            if a.i64("TextFormat").unwrap_or_default() != 0 {
                continue;
            }
            let Some(text) = a.str("Text") else { continue };
            let threshold = match text.trim_end_matches(['。', '.']) {
                "无法被阻挡" | "不可阻挡" => Some(u8::MAX),
                t => t
                    .strip_prefix("只能被阻挡数大于等于")
                    .and_then(|s| s.strip_suffix("的单位阻挡"))
                    .and_then(|s| s.parse::<u8>().ok())
                    .filter(|n| *n > 1),
            };
            if let Some(n) = threshold {
                required_block = required_block.max(n);
                warnings.insert("handbook_block_inference".into());
            }
        }
    }
    required_block
}

impl Enemy {
    pub(super) fn load(
        pkg: &Package,
        row: Record<'_>,
        rules: &Rules,
        id: &str,
        scale: f32,
        warnings: &mut BTreeSet<String>,
    ) -> Result<Enemy> {
        let fields = Definition::load(pkg, row, id)?;
        let prefab = fields
            .outer("PrefabKey")
            .and_then(|r| r.str("MValue"))
            .unwrap_or(id);
        let book = pkg
            .record("enemy_handbook_table", "EnemyData", id)
            .or_else(|| pkg.record("enemy_handbook_table", "EnemyData", prefab));
        let damage = book.and_then(|r| r.list("DamageType"));
        let damage_type = damage
            .and_then(|d| d.i64(0))
            .and_then(|i| pkg.enum_name("enum__Torappu_EnemyHandBookDamageType", i));
        let atk = fields.int("Atk", 0);
        let mut aspd = fields.float("AttackSpeed", 100.);
        let base = fields.float("BaseAttackTime", 1.);
        let method = fields.outer_integer("ApplyWay", 1);
        let attacks =
            method != 0 && damage_type != Some("NO_DAMAGE") && atk > 0 && aspd > 0. && base > 0.;
        ensure!(damage_type != Some("HEAL"), "support_enemy");
        if attacks && (damage_type.is_none() || damage.is_some_and(|d| d.len() > 1)) {
            warnings.insert("ambiguous_enemy_damage".into());
        }
        if fields.layers.iter().any(|r| {
            r.records("Skills").next().is_some() || r.records("TalentBlackboard").next().is_some()
        }) || book.is_some_and(|r| r.records("AbilityList").next().is_some())
        {
            warnings.insert("enemy_abilities_not_simulated".into());
        }
        if fields.outer_integer("LevelType", 0) >= 2 {
            warnings.insert("boss_phases_not_simulated".into());
        }
        let volume = fields.int("BlockVolume", -1);
        let block = if volume < 0 {
            fields.int("BlockCnt", 1)
        } else {
            volume
        };
        let required_block = required_block(book, warnings);
        let radius = fields
            .outer("RangeRadius")
            .and_then(|r| r.f32("MValue"))
            .unwrap_or_default();
        let mut out = Enemy {
            id: id.into(),
            hp: fields.int("MaxHp", 0),
            attack: if attacks { atk } else { 0 },
            defense: fields.int("Def_", 0),
            res: fields.float("MagicResistance", 0.).round() as i32,
            interval: FPS,
            speed: fields.float("MoveSpeed", 1.),
            radius: if method >= 2 { radius.max(0.) } else { 0. },
            block: if block <= 0 || block > 16 {
                u8::MAX
            } else {
                block as u8
            },
            life: fields.outer_integer("LifePointReduce", 1).try_into()?,
            effect: if damage_type == Some("MAGIC") {
                Effect::Arts
            } else {
                Effect::Physical
            },
            regeneration: fields.float("HpRecoveryPerSec", 0.).round() as i32,
            mass: fields.int("MassLevel", 0),
            taunt: fields.int("TauntLevel", 0),
            required_block,
        };
        rules.adjust(&mut out, &mut aspd, warnings)?;
        if attacks {
            ensure!(aspd.is_finite(), "invalid_attack_speed");
            out.interval = period(base, aspd.max(20.))?;
        }
        out.scale_and_validate(scale, warnings)?;
        if fields
            .outer("NotCountInTotal")
            .is_some_and(|r| r.bool("MValue") == Some(true))
        {
            bail!("nonstandard_victory_target")
        }
        Ok(out)
    }

    fn scale_and_validate(&mut self, scale: f32, warnings: &mut BTreeSet<String>) -> Result<()> {
        self.speed = if self.speed > 0. {
            self.speed.max(0.1) * scale
        } else {
            self.speed * scale
        };
        ensure!(
            self.speed.is_finite() && (0.001..=100.0).contains(&self.speed),
            "stationary_or_invalid_enemy"
        );
        ensure!(
            (1..=1_000_000_000).contains(&self.hp)
                && (0..=10_000_000).contains(&self.attack)
                && self.radius.is_finite()
                && (0.0..=1024.0).contains(&self.radius)
                && self.life >= 0,
            "invalid_enemy_stats"
        );
        // 完美通关要求所有计数目标死亡，包括漏过时不扣耐久的奖励目标。
        if self.life == 0 {
            warnings.insert("bonus_targets_required_for_perfect".into());
        }
        Ok(())
    }
}
