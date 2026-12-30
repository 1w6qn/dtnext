use crate::map::Facing;
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{Package, Record};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Blower {
    pub(crate) dir: Facing,
    pub(crate) attack: [f32; 3],
    pub(crate) speed: [f32; 3],
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Highland {
    pub(crate) up: f32,
    pub(crate) down: f32,
}

pub(in crate::rules) fn definition<'a>(
    pkg: &'a Package,
    unit: Record<'_>,
    id: &str,
) -> Result<(Record<'a>, Record<'a>, (i64, i64))> {
    let inst = unit.table("Inst").context("missing_device_instance")?;
    let token = pkg.character(id).context("missing_device_definition")?;
    let grade = (
        inst.i64("Phase").context("missing_device_phase")?,
        inst.i64("Level").context("missing_device_level")?,
    );
    let phase = token
        .list("Phases")
        .and_then(|phases| phases.table(grade.0.try_into().ok()?))
        .context("invalid_device_phase")?;
    ensure!(
        inst.str("CharacterKey") == Some(id)
            && phase.str("CharacterPrefabKey") == Some(id)
            && phase
                .i64("MaxLevel")
                .is_some_and(|n| (1..=n).contains(&grade.1))
            && inst.i64("PotentialRank") == Some(0)
            && token.table("Trait").is_none()
            && unit.records("MasterInfos").next().is_none(),
        "unsupported_field_device_configuration"
    );
    Ok((token, phase, grade))
}

// 地形增伤控制没有技能，但关卡也用 OverrideSkillBlackboard 改写其天赋黑板。
pub(in crate::rules) fn parameters<const N: usize>(
    base: Record<'_>,
    unit: Record<'_>,
    keys: [&str; N],
) -> Result<[f32; N]> {
    let mut values = [0.; N];
    for (record, field) in [(base, "Blackboard"), (unit, "OverrideSkillBlackboard")] {
        let mut seen = [false; N];
        for param in record.records(field) {
            let key = param
                .nonempty_str("Key")
                .context("missing_field_parameter")?;
            let i = keys
                .iter()
                .position(|&name| name == key)
                .with_context(|| format!("unknown_field_parameter:{key}"))?;
            ensure!(
                !seen[i] && param.nonempty_str("ValueStr").is_none(),
                "ambiguous_field_parameter:{key}"
            );
            seen[i] = true;
            values[i] = param
                .f32("Value")
                .filter(|v| v.is_finite())
                .with_context(|| format!("invalid_field_parameter:{key}"))?;
        }
        if field == "Blackboard" {
            for (key, present) in keys.into_iter().zip(seen) {
                ensure!(present, "missing_field_parameter:{key}");
            }
        }
    }
    Ok(values)
}

pub(super) fn blower(pkg: &Package, unit: Record<'_>) -> Result<Blower> {
    let (token, phase, grade) = definition(pkg, unit, "trap_013_blower")?;
    let dir = match unit
        .i64("Direction")
        .and_then(|d| pkg.enum_name("enum__Torappu_SharedConsts_Direction", d))
    {
        Some("UP") => Facing::Up,
        Some("RIGHT") => Facing::Right,
        Some("DOWN") => Facing::Down,
        Some("LEFT") => Facing::Left,
        _ => bail!("invalid_blower_direction"),
    };
    let slot = token
        .list("Skills")
        .and_then(|slots| slots.table(0))
        .context("missing_blower_slot")?;
    ensure!(
        unit.i64("SkillIndex") == Some(0)
            && slot.str("SkillId") == Some("sktok_blower")
            && slot.nonempty_str("OverridePrefabKey").is_none()
            && slot.nonempty_str("OverrideTokenKey").is_none()
            && dtnext_rules_core::character::skill_unlock_requirement(&slot)
                .is_some_and(|required| grade >= required)
            && token.records("Talents").next().is_none()
            && phase.str("RangeId") == Some("3-2"),
        "unsupported_blower_configuration"
    );
    let rank = unit
        .i64("MainSkillLvl")
        .context("missing_blower_skill_level")?;
    let skill = pkg
        .skill("sktok_blower")
        .and_then(|s| s.list("Levels"))
        .and_then(|levels| levels.table(usize::try_from(rank).ok()?.checked_sub(1)?))
        .context("invalid_blower_skill_level")?;
    ensure!(
        skill.enum_name("SkillType", "enum__Torappu_SkillType") == Some("PASSIVE")
            && skill.str("PrefabId") == Some("sktok_blower")
            && skill.nonempty_str("RangeId").is_none_or(|r| r == "3-2"),
        "unsupported_blower_skill"
    );
    let [forward, side, reverse, tailwind, headwind] = parameters(
        skill,
        unit,
        [
            "blower_s_character[equal].atk",
            "blower_s_character[vertical].atk",
            "blower_s_character[opposite].atk",
            "blower_s_enemy[equal].move_speed",
            "blower_s_enemy[opposite].move_speed",
        ],
    )?;
    Ok(Blower {
        dir,
        attack: [forward, side, reverse],
        // 两级技能均只对同向、逆向移动的敌人施加移速修正。
        speed: [tailwind, 0., headwind],
    })
}

pub(super) fn highland(pkg: &Package, unit: Record<'_>) -> Result<Highland> {
    let (token, _, grade) = definition(pkg, unit, "trap_103_ymdgct")?;
    ensure!(
        token.records("Skills").next().is_none() && unit.i64("SkillIndex") == Some(-1),
        "unsupported_highland_skill"
    );
    let mut source = None;
    for talent in token.records("Talents") {
        let mut active = None;
        for candidate in talent.records("Candidates") {
            let unlock = candidate
                .table("UnlockCondition")
                .context("missing_highland_unlock")?;
            let required = (
                unlock.i64("Phase").context("missing_highland_phase")?,
                unlock.i64("Level").context("missing_highland_level")?,
            );
            if grade >= required && candidate.i64("RequiredPotentialRank") == Some(0) {
                active = Some(candidate);
            }
        }
        let Some(active) = active else { continue };
        match active.str("PrefabKey") {
            Some("1") if source.is_none() => source = Some(active),
            Some("2") if active.records("Blackboard").next().is_none() => {}
            _ => bail!("unsupported_highland_talent"),
        }
    }
    let [up, down] = parameters(
        source.context("missing_highland_talent")?,
        unit,
        [
            "ymdgct_damage_scale[up].damage_scale",
            "ymdgct_damage_scale[down].damage_scale",
        ],
    )?;
    ensure!(up > 0. && down >= 0., "invalid_highland_multiplier");
    Ok(Highland { up, down })
}
