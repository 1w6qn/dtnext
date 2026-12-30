use super::devices::{fields, known_token_bundle};
use anyhow::{Context, Result, ensure};
use dtnext_data::{Package, Record};
use serde::Serialize;

pub(super) const ID: &str = "trap_162_lrctrl";
const SKILL: &str = "sktok_lrctrl";

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct PollutionTile {
    pub initial: bool,
    pub mutable: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Pollution {
    pub damage: i32,
    pub sp: f32,
}

pub(super) fn load(pkg: &Package, unit: Record<'_>) -> Result<Pollution> {
    ensure!(known_token_bundle(pkg), "unverified_pollution_controller");
    let (token, _, grade) = fields::definition(pkg, unit, ID)?;
    let slot = token
        .list("Skills")
        .filter(|v| v.len() == 1)
        .and_then(|v| v.table(0))
        .context("missing_pollution_skill")?;
    ensure!(
        unit.i64("SkillIndex") == Some(0)
            && slot.str("SkillId") == Some(SKILL)
            && slot.nonempty_str("OverridePrefabKey").is_none()
            && slot.nonempty_str("OverrideTokenKey").is_none()
            && dtnext_rules_core::character::skill_unlock_requirement(&slot)
                .is_some_and(|required| grade >= required),
        "unsupported_pollution_skill"
    );
    let talent = token
        .list("Talents")
        .filter(|v| v.len() == 1)
        .and_then(|v| v.table(0))
        .and_then(|v| v.list("Candidates"))
        .filter(|v| v.len() == 1)
        .and_then(|v| v.table(0))
        .context("missing_pollution_controller_talent")?;
    let unlock = talent
        .table("UnlockCondition")
        .context("missing_pollution_unlock")?;
    ensure!(
        talent.str("PrefabKey") == Some("1")
            && talent.i64("RequiredPotentialRank") == Some(0)
            && unlock.i64("Phase") == Some(0)
            && unlock.i64("Level") == Some(1)
            && talent.records("Blackboard").next().is_none(),
        "unsupported_pollution_controller_talent"
    );
    // 控制器的天赋从选中技能复制两个黑板参数。技能等级和装置自身等级彼此独立。
    let rank = unit
        .i64("MainSkillLvl")
        .context("missing_pollution_skill_level")?;
    let skill = pkg
        .skill(SKILL)
        .and_then(|s| s.list("Levels"))
        .and_then(|v| v.table(usize::try_from(rank).ok()?.checked_sub(1)?))
        .context("invalid_pollution_skill_level")?;
    ensure!(
        skill.enum_name("SkillType", "enum__Torappu_SkillType") == Some("PASSIVE")
            && skill.nonempty_str("PrefabId").is_none(),
        "unsupported_pollution_skill_template"
    );
    let [damage, sp] = fields::parameters(skill, unit, ["damage", "sp_recover_ratio"])?;
    ensure!(
        damage > 0. && damage < i32::MAX as f32 && damage.fract() == 0. && (-1.0..0.).contains(&sp),
        "invalid_pollution_parameters"
    );
    Ok(Pollution {
        damage: damage as i32,
        sp,
    })
}
