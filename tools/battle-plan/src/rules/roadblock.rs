use anyhow::{Context, Result, ensure};
use dtnext_data::{Package, Record};

pub(super) const ID: &str = "trap_020_roadblock";
pub(super) const SKILL: &str = "sktok_roadblock";

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub(crate) struct Barrier {
    pub id: String,
    pub hp: i32,
    pub defense: i32,
    pub res: i32,
    pub taunt: i32,
    pub stop_radius: f32,
    pub hit_radius: f32,
    pub original_deploy: u8,
}

pub(super) fn load(
    pkg: &Package,
    unit: Record<'_>,
    phase: Record<'_>,
    skill: Record<'_>,
    original_deploy: u8,
) -> Result<Barrier> {
    // 两个半径只在这批发布中核对过。btl_pfb_tokens_0 的本体允许普通单位通行，
    // [uc]skills 的光环仅使带 mark_neutral[effect] 的单位停止移动，离开或拆除即解除。
    ensure!(
        super::devices::known_token_bundle(pkg),
        "unverified_roadblock_prefab"
    );
    let inst = unit.table("Inst").context("missing_device_instance")?;
    ensure!(
        inst.str("CharacterKey") == Some(ID)
            && inst.i64("Phase") == Some(0)
            && inst.i64("PotentialRank") == Some(0)
            && unit.records("MasterInfos").next().is_none()
            && unit.records("OverrideSkillBlackboard").next().is_none()
            && skill.str("PrefabId") == Some(SKILL)
            && skill.str("Description")
                == Some("可以阻挡乌萨斯平民与斗士塔露拉前进。可被我方单位击毁")
            && skill.records("Blackboard").next().is_none(),
        "unsupported_roadblock_override"
    );
    let level = inst.i64("Level").context("missing_device_level")?;
    let data = phase
        .records("AttributesKeyFrames")
        .find(|r| r.i64("Level") == Some(level))
        .and_then(|r| r.table("Data"))
        .context("missing_roadblock_keyframe")?;
    let number = |key| -> Result<i32> {
        data.i64(key)
            .and_then(|n| n.try_into().ok())
            .with_context(|| format!("invalid_roadblock_attribute:{key}"))
    };
    let hp = number("MaxHp")?;
    let defense = number("Def")?;
    let res = data
        .f32("MagicResistance")
        .context("missing_roadblock_resistance")?;
    ensure!(
        hp > 0
            && defense >= 0
            && (0.0..=100.0).contains(&res)
            && res.fract() == 0.
            && number("BlockCnt")? == 0
            && number("Atk")? == 0
            && data.f32("HpRecoveryPerSec") == Some(0.),
        "unsupported_roadblock_attributes"
    );
    Ok(Barrier {
        id: ID.to_owned(),
        hp,
        defense,
        res: res as i32,
        taunt: number("TauntLevel")?,
        stop_radius: 0.6,
        hit_radius: 0.25,
        original_deploy,
    })
}
