use super::{Attributes, Modifier};
use crate::{stage::frames, stage::presets::Presets};
use anyhow::{Context, Result, ensure};
use dtnext_data::{Package, Record};
use serde::Serialize;
use std::collections::BTreeMap;

pub(super) const CRATE: &str = "trap_001_crate";
const STONE: &str = "trap_027_stone";
const BARRICADE: &str = "trap_097_hstone";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Obstacle {
    pub id: String,
    pub reroutes: bool,
    pub hp: i32,
    pub defense: i32,
    pub res: i32,
    pub block: u8,
    pub taunt: i32,
    pub block_radius_sq: f32,
    pub hit_radius: f32,
    pub original_deploy: u8,
}

impl Obstacle {
    // 097 属于 EntityCategory.DEFAULT，箱子与碎石则是 OBSTACLE。
    pub(crate) fn default_target(&self) -> bool {
        self.id == BARRICADE
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct ObstaclePreset {
    pub cell: u16,
    pub hidden: bool,
    pub obstacle: Obstacle,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct CrateCard {
    pub key: String,
    pub hidden: bool,
    pub obstacle: Obstacle,
    pub cost: i32,
    pub cooldown: u32,
    pub count: u32,
}

pub(super) struct Adjustments {
    stats: BTreeMap<String, Attributes>,
    initial: Option<i32>,
}

impl Adjustments {
    pub(super) fn new(preset: &Presets<'_>) -> Self {
        Self {
            stats: preset
                .token_insts
                .iter()
                .chain(&preset.token_cards)
                .filter(|p| supported(&p.id))
                .map(|p| (p.id.clone(), Attributes::default()))
                .collect(),
            initial: preset
                .token_cards
                .iter()
                .any(|p| p.id == CRATE)
                .then_some(0),
        }
    }

    pub(super) fn modify_count(&mut self, m: &Modifier) -> Result<bool> {
        let Some(adjustment) = self.initial.as_mut() else {
            return Ok(false);
        };
        if !matches!(
            m.key.as_str(),
            "global_token_cnt_add" | "cbuff_token_initial_cnt"
        ) || m.origin.is_some()
            || m.duplicate.is_some()
            || m.tile != 3
            || m.values.len() != 1
            || !(m.profession == 256 && m.targets.is_empty()
                || matches!(m.profession, 256 | 1023)
                    && m.targets.len() == 1
                    && m.text("char").ok() == Some(CRATE))
        {
            return Ok(false);
        }
        *adjustment = adjustment
            .checked_add(m.integer("value")?)
            .context("invalid_crate_count")?;
        Ok(true)
    }

    pub(super) fn apply(&mut self, m: &Modifier) -> Result<bool> {
        let mut matched = false;
        if m.profession & 256 != 0 && m.tile & 1 != 0 {
            for (id, attrs) in &mut self.stats {
                if m.matches(id, "char") {
                    matched |= m.apply_attributes(attrs)?;
                }
            }
        }
        Ok(matched)
    }
}

pub(crate) fn supported(id: &str) -> bool {
    matches!(id, CRATE | STONE | BARRICADE)
}

// btl_pfb_tokens_0 的两种装置由本体阻挡敌人，技能槽中只有说明性被动。
// 2.8.01 的 rogue2_b-3 在 SkillIndex=-1 时仍可观测到碎石受击直至离场。
pub(crate) fn passive(pkg: &Package, id: &str, token: Record<'_>, rank: i64) -> Result<()> {
    let (skill_id, description) = match id {
        CRATE => ("sktok_crate", "设置障碍，改变敌人的行进路线"),
        STONE => ("sktok_stone", "初始部署在场景中，改变敌人的行进路线"),
        _ => anyhow::bail!("unknown_obstacle"),
    };
    ensure!(
        super::devices::known_token_bundle(pkg),
        "unverified_obstacle_prefab"
    );
    let slots = token.list("Skills").context("missing_device_skill_slot")?;
    let slot = slots.table(0).context("missing_device_skill_slot")?;
    let levels = pkg
        .skill(skill_id)
        .and_then(|s| s.list("Levels"))
        .context("missing_device_skill")?;
    let skill = levels.table(0).context("missing_device_skill_level")?;
    ensure!(
        token.i64("Profession") == Some(256)
            && token.table("Trait").is_none()
            && token.records("Talents").next().is_none()
            && slots.len() == 1
            && slot.str("SkillId") == Some(skill_id)
            && slot.nonempty_str("OverridePrefabKey").is_none()
            && slot.nonempty_str("OverrideTokenKey").is_none()
            && rank == 1
            && levels.len() == 1
            && skill.enum_name("SkillType", "enum__Torappu_SkillType") == Some("PASSIVE")
            && skill.nonempty_str("PrefabId").is_none()
            && skill.records("Blackboard").next().is_none()
            && skill
                .str("Description")
                .is_some_and(|s| s.starts_with(description) && s.contains("敌人会破坏此")),
        "unsupported_obstacle_skill"
    );
    Ok(())
}

#[derive(PartialEq)]
struct Base {
    hp: i32,
    defense: i32,
    res: f32,
    block: i32,
    taunt: i32,
    cost: i32,
    respawn: i32,
}

impl Base {
    fn read(phase: Record<'_>, level: i64) -> Result<Self> {
        let row = crate::roster::FrameAttributes::read(phase, level)?;
        let int = |key| -> Result<i32> {
            row.integer(key)
                .with_context(|| format!("missing_obstacle_attribute:{key}"))
        };
        ensure!(
            int("Atk")? == 0 && row.float("HpRecoveryPerSec") == Some(0.),
            "unsupported_obstacle_regen_or_attack"
        );
        Ok(Self {
            hp: int("MaxHp")?,
            defense: int("Def")?,
            res: row
                .float("MagicResistance")
                .context("missing_obstacle_resistance")?,
            block: int("BlockCnt")?,
            taunt: int("TauntLevel")?,
            cost: int("Cost")?,
            respawn: int("RespawnTime")?,
        })
    }
}

fn load(
    pkg: &Package,
    unit: Record<'_>,
    id: &str,
    original_deploy: u8,
    changes: &Adjustments,
) -> Result<(Obstacle, i32, u32)> {
    let token = pkg.character(id).context("missing_device_definition")?;
    let inst = unit.table("Inst").context("missing_device_instance")?;
    let phase = token
        .list("Phases")
        .and_then(|rows| rows.table(0))
        .context("missing_device_phase")?;
    let level = inst.i64("Level").context("missing_device_level")?;
    ensure!(
        inst.str("CharacterKey") == Some(id)
            && inst.i64("Phase") == Some(0)
            && inst.i64("PotentialRank") == Some(0)
            && phase.str("CharacterPrefabKey") == Some(id)
            && (0..=phase.i64("MaxLevel").context("missing_device_level_cap")?).contains(&level)
            && [
                "MasterInfos",
                "OverrideSkillBlackboard",
                "OverrideTalents",
                "UniEquipIds"
            ]
            .into_iter()
            .all(|key| unit.list(key).is_none_or(|list| list.is_empty())),
        "unsupported_obstacle_configuration"
    );
    if id == BARRICADE {
        // 城防路障由本体阻挡，预置没有技能。保留原通行掩码，且未设置障碍寻路代价。
        ensure!(
            super::devices::known_token_bundle(pkg)
                && token.i64("Profession") == Some(256)
                && token.table("Trait").is_none()
                && token.records("Talents").next().is_none()
                && token.list("Skills").is_some_and(|v| v.is_empty())
                && unit.i64("SkillIndex") == Some(-1),
            "unsupported_city_barricade"
        );
    } else {
        ensure!(
            matches!(unit.i64("SkillIndex"), Some(-1 | 0)),
            "unsupported_obstacle_configuration"
        );
        passive(
            pkg,
            id,
            token,
            unit.i64("MainSkillLvl")
                .context("missing_device_skill_level")?,
        )?;
    }
    let base = Base::read(phase, level)?;
    // 个别箱石原始等级为 0，沿用只接纳属性恒定的限制。城防路障按实际等级插值。
    if id != BARRICADE {
        for frame in phase.records("AttributesKeyFrames") {
            let at = frame
                .i64("Level")
                .context("missing_obstacle_keyframe_level")?;
            ensure!(
                Base::read(phase, at)? == base,
                "variable_obstacle_keyframes"
            );
        }
    }
    let attrs = &changes.stats[id];
    let hp = attrs.edit("max_hp", base.hp as f32).round();
    let defense = attrs.edit("def", base.defense as f32).round();
    let res = attrs.edit("magic_resistance", base.res).round();
    let block = attrs.edit("block_cnt", base.block as f32).round();
    let cost = attrs.edit("cost", base.cost as f32).ceil().max(0.);
    ensure!(
        (1.0..i32::MAX as f32).contains(&hp)
            && (0.0..i32::MAX as f32).contains(&defense)
            && (0.0..=100.0).contains(&res)
            && (0.0..=u8::MAX as f32).contains(&block)
            && cost < i32::MAX as f32,
        "invalid_obstacle_attributes"
    );
    let cooldown = frames(attrs.edit("respawn_time", base.respawn as f32).max(0.))?;
    let obstacle = Obstacle {
        id: id.into(),
        reroutes: id != BARRICADE,
        hp: hp as i32,
        defense: defense as i32,
        res: res as i32,
        block: block as u8,
        taunt: base.taunt,
        block_radius_sq: 0.2,
        hit_radius: 0.25,
        original_deploy,
    };
    Ok((obstacle, cost as i32, cooldown))
}

pub(super) fn placed(
    pkg: &Package,
    unit: Record<'_>,
    id: &str,
    original_deploy: u8,
    changes: &Adjustments,
) -> Result<Obstacle> {
    Ok(load(pkg, unit, id, original_deploy, changes)?.0)
}

pub(super) fn card(
    pkg: &Package,
    row: Record<'_>,
    key: &str,
    hidden: bool,
    changes: &Adjustments,
) -> Result<CrateCard> {
    let (obstacle, cost, cooldown) = load(pkg, row, CRATE, 0, changes)?;
    let count = row
        .i64("InitialCnt")
        .and_then(|n| n.checked_add(i64::from(changes.initial?)))
        .and_then(|n| n.try_into().ok())
        .context("invalid_crate_count")?;
    Ok(CrateCard {
        key: key.into(),
        hidden,
        obstacle,
        cost,
        cooldown,
        count,
    })
}
