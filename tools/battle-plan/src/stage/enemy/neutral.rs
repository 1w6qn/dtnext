use super::Definition;
use anyhow::{Context, Result, ensure};
use dtnext_data::Package;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub(crate) struct MinerEngagement {
    pub capacity: u8,
    pub targets: PatrolFilter,
    pub radius: f32,
    pub release_radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PatrolFilter {
    Escort,
    Miner,
    Ground,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NeutralRule {
    Civilian {
        penalty: i32,
    },
    MinerEngagement(MinerEngagement),
    Guard {
        only_neutral: bool,
        range: f32,
        windup: u32,
        melee_windup: u32,
        projectile_speed: Option<f32>,
        melee_projectile: bool,
        block: u8,
    },
}

// 路障与纠察官筛选 mark_neutral[effect]，常规对立阵营索敌则包含所有中立单位。
// 仅标识预制体的常驻标记，能否载入该单位仍由 load 单独判定。
pub(crate) fn escort_marker(prefab: &str) -> bool {
    matches!(
        prefab,
        "enemy_3001_upeopl" | "enemy_3002_ftrtal" | "enemy_3010_mcreep"
    )
}

fn engagement(fields: &Definition<'_>, id: &str) -> Option<MinerEngagement> {
    // enm_pfb_27 的 mainline16_g[block_mcreep] 只选 enemy_mcreep_able_to_be_blocked。
    // fearpj 有同名黑板但没有该能力。
    let base = id.strip_suffix("_2").unwrap_or(id);
    let capacity = match base {
        "enemy_10120_uaghst" | "enemy_10125_uacomd" | "enemy_10126_rkbomb" => 1,
        "enemy_10123_uareap" | "enemy_10124_uashld" | "enemy_10127_rkmbst" => 3,
        _ => return None,
    };
    let radius = fields.talent("BlockMcreep.range_radius")?;
    let extra = fields.talent("BlockMcreep.range_radius_add")?;
    (fields.outer("PrefabKey")?.str("MValue")? == id
        && fields.outer_integer("Motion", 0) == 0
        && fields.talent("BlockMcreep.block_mcreep_cnt")? == f32::from(capacity)
        && radius == 0.9
        && extra == 0.1)
        .then_some(MinerEngagement {
            capacity,
            targets: match base {
                "enemy_10127_rkmbst" => PatrolFilter::Miner,
                "enemy_10123_uareap" => PatrolFilter::Ground,
                _ => PatrolFilter::Escort,
            },
            radius,
            release_radius: radius + extra,
        })
}

fn miner_talents(fields: &Definition<'_>, id: &str) -> Result<&'static [&'static str]> {
    const FEAR_DAMAGE: &str = "FearLoseBlood.value";
    const WORK: &str = "TileEscapeShadowManager.times";
    const HEAL: &str = "GetHeal.heal_scale";
    let damage = fields.talent(FEAR_DAMAGE);
    let immune = fields
        .attribute("FearedImmune")
        .and_then(|v| v.bool("MValue"));
    ensure!(
        fields
            .outer("NotCountInTotal")
            .and_then(|v| v.bool("MValue"))
            == Some(true),
        "unsupported_mcreep_override"
    );
    // main_16-08 的 _a 是完整的关内定义，不继承普通矿工的工作次数与治疗倍率。
    if id == "enemy_3010_mcreep_a" {
        ensure!(
            fields.layers.len() == 1
                && fields.int("MaxHp", 0) == 12000
                && immune == Some(true)
                && damage == Some(0.),
            "unsupported_mcreep_override"
        );
        return Ok(&[FEAR_DAMAGE]);
    }
    // 同关普通矿工只把恐惧失血改成零，仍然可以陷入恐惧。
    ensure!(
        fields.talent(WORK) == Some(3.)
            && fields.talent(HEAL) == Some(0.5)
            && (damage == Some(200.)
                || damage == Some(0.)
                    && fields.layers.len() == 2
                    && fields.int("MaxHp", 0) == 3000
                    && immune == Some(false)),
        "unsupported_mcreep_override"
    );
    Ok(&[WORK, HEAL, FEAR_DAMAGE])
}

fn civilian(fields: &Definition<'_>, id: &str, prefab: &str) -> Result<NeutralRule> {
    // enm_pfb_20 的 upeople_t 独立于入点扣分。每种预制体的天赋名区分大小写。
    let (description, talents, penalty): (&str, &[&str], i32) = match prefab {
        "enemy_3001_upeopl" => {
            let parasitic = id == "enemy_3001_upeopl_a";
            let penalty = match fields.talent("dead.value") {
                Some(-1.) => 1,
                Some(0.) if !parasitic => 0,
                _ => anyhow::bail!("unsupported_civilian_death_penalty"),
            };
            if parasitic {
                ensure!(
                    fields
                        .entry("TalentBlackboard", "Key", "parasitic")
                        .and_then(|v| v.str("ValueStr"))
                        == Some("true"),
                    "unsupported_civilian_parasitic_override"
                );
            }
            (
                "<@eb.key>友好单位</>撤回保护目标时不扣除关卡生命值，死亡时扣除关卡生命值;不计入歼灭数",
                if parasitic {
                    &["dead.value", "parasitic"]
                } else {
                    &["dead.value"]
                },
                penalty,
            )
        }
        "enemy_3002_ftrtal" => {
            ensure!(
                fields.talent("dead.value") == Some(-2.)
                    && fields.talent("halfhp.def") == Some(0.5)
                    && fields.talent("halfhp.magic_resistance") == Some(0.5),
                "unsupported_ftrtal_override"
            );
            (
                "<@eb.key>友好单位</>进入侵入点时不扣除关卡生命值，死亡时扣除关卡生命值;不计入歼灭数",
                &["dead.value", "halfhp.def", "halfhp.magic_resistance"],
                2,
            )
        }
        "enemy_3010_mcreep" => {
            // enm_pfb_28 只有 reach_exit 和恐惧失血等效果，没有 upeople_t 扣分天赋。
            (
                "友方单位，在医疗干员攻击范围内可恢复生命",
                miner_talents(fields, id)?,
                0,
            )
        }
        "enemy_3003_alymot" => (
            "<@eb.key>友好单位</>，撤回保护目标时不扣除关卡生命值，死亡时扣除关卡生命值",
            &["Dead.value"],
            match fields.talent("Dead.value") {
                Some(-2.) => 2,
                Some(-1.) => 1,
                _ => anyhow::bail!("unsupported_civilian_death_penalty"),
            },
        ),
        "enemy_3004_speople" => {
            // speople_t 改变 vgctrl 的血债值，不对目标生命生效。血债机制另行报告。
            const DEATH: &str = "Passive.speople_dead_vg.sp";
            const PERIODIC: &str = "Passive.speople_modify_vg.sp";
            ensure!(
                matches!(fields.talent(DEATH), Some(40. | 200.))
                    && fields.talent(PERIODIC) == Some(-1.),
                "unsupported_civilian_debt_override"
            );
            (
                "<@eb.key>友好单位</>撤回保护目标时不扣除关卡生命值；死亡时会使<@eb.key>“血债账款”</>大幅增加",
                &[DEATH, PERIODIC],
                0,
            )
        }
        _ => anyhow::bail!("unsupported_civilian_prefab"),
    };
    // 运输艇虽有面板攻击力，ApplyWay 为 NONE，预制体也没有 Attack 或 Combat。
    let attack = match prefab {
        "enemy_3003_alymot" => 100,
        "enemy_3002_ftrtal" => 600,
        "enemy_3010_mcreep" => 500,
        _ => 0,
    };
    ensure!(
        fields.outer_integer("LifePointReduce", -1) == 0
            && fields.int("Atk", -1) == attack
            && fields.outer("Description").and_then(|v| v.str("MValue")) == Some(description)
            && fields
                .layers
                .iter()
                .flat_map(|r| r.records("TalentBlackboard"))
                .all(|v| v.str("Key").is_some_and(|key| talents.contains(&key))),
        "unsupported_civilian_override"
    );
    Ok(NeutralRule::Civilian { penalty })
}

pub(super) fn load(
    pkg: &Package,
    id: &str,
    fields: &Definition<'_>,
) -> Result<Option<NeutralRule>> {
    // 仅下列发布已对齐 enm_pfb_6/20、enm_art_6 与 [uc]projectiles 的内容标识。
    let Some(release) = &pkg.release else {
        return Ok(None);
    };
    if release.client_version.as_deref() != Some("2.8.01")
        || !matches!(
            release.res_version.as_deref(),
            Some(
                "26-12-16-17-03-02-23582173"
                    | "26-12-17-13-47-37-69677923"
                    | "26-12-23-16-38-06-15908684"
            )
        )
    {
        return Ok(None);
    }
    let current = release.res_version.as_deref() == Some("26-12-23-16-38-06-15908684");
    if current && let Some(rule) = engagement(fields, id) {
        return Ok(Some(NeutralRule::MinerEngagement(rule)));
    }
    // enm_pfb_24 的劳工为友方，常驻 [3,21,7,15]。出门单独通知生息演算，
    // enemy_xbmsn[dead] 只在死亡时按 1.value 加减生命点。
    if current && id == "enemy_7034_xbmsn" && fields.talent("1.value") == Some(-1.) {
        ensure!(
            fields.layers.len() == 2
                && fields.outer("PrefabKey").and_then(|r| r.str("MValue")) == Some(id)
                && fields.outer("ApplyWay").is_none()
                && fields.outer_integer("Motion", -1) == 0
                && fields.outer_integer("LifePointReduce", -1) == 0
                && fields
                    .outer("NotCountInTotal")
                    .and_then(|v| v.bool("MValue"))
                    == Some(true)
                && fields.int("MaxHp", 0) == 5000
                && fields.int("Atk", 0) == 1
                && fields
                    .layers
                    .iter()
                    .all(|r| r.records("Skills").next().is_none()
                        && r.records("TalentBlackboard")
                            .all(|v| v.str("Key") == Some("1.value"))),
            "unsupported_xbmsn_override"
        );
        return Ok(Some(NeutralRule::Civilian { penalty: 1 }));
    }

    // Attack 与 Combat 分别引用远程和受阻时的动作。帧数取原速 30 FPS
    // 的 OnAttack 事件，不含索敌、移动停顿和弹体飞行时间。
    let (prefab, method, windup, melee_windup, block) = match id {
        "enemy_3001_upeopl" | "enemy_3001_upeopl_1" => ("enemy_3001_upeopl", 0, 0, 0, 0),
        "enemy_3001_upeopl_a" if current => ("enemy_3001_upeopl", 0, 0, 0, 0),
        "enemy_3002_ftrtal" if current => (id, 2, 0, 0, 0),
        "enemy_3010_mcreep" | "enemy_3010_mcreep_a" if current => ("enemy_3010_mcreep", 1, 0, 0, 0),
        "enemy_3003_alymot" | "enemy_3004_speople" => (id, 0, 0, 0, 0),
        "enemy_1107_uoffcr" | "enemy_1107_uoffcr_2" => (id, 1, 15, 15, 1),
        "enemy_1108_uterer" | "enemy_1108_uterer_2" => (id, 1, 12, 12, 1),
        "enemy_1109_uabone" | "enemy_1109_uabone_2" => (id, 2, 16, 15, 1),
        "enemy_1110_uamord" | "enemy_1110_uamord_2" => (id, 2, 19, 19, 1),
        "enemy_1111_ucommd" | "enemy_1111_ucommd_2" => (id, 1, 17, 18, 2),
        _ => return Ok(None),
    };
    let talulah = id == "enemy_3002_ftrtal";
    ensure!(
        fields.outer("PrefabKey").and_then(|v| v.str("MValue")) == Some(prefab)
            && fields.outer_integer("Motion", -1) == 0
            && fields.outer_integer("ApplyWay", -1) == method
            && fields
                .layers
                .iter()
                .flat_map(|r| r.records("Skills"))
                .all(|skill| {
                    talulah
                        && matches!(
                            skill.str("PrefabKey"),
                            Some(
                                "DragonFire" | "DanceFire" | "DragonFire[Half]" | "DanceFire[Half]"
                            )
                        )
                }),
        "unsupported_neutral_override"
    );
    if method == 0 || talulah || prefab == "enemy_3010_mcreep" {
        return civilian(fields, id, prefab).map(Some);
    }

    let book = fields.handbook(pkg, id).context("missing_guard_handbook")?;
    let damage = book
        .list("DamageType")
        .filter(|v| v.len() == 1)
        .and_then(|v| v.i64(0))
        .and_then(|n| pkg.enum_name("enum__Torappu_EnemyHandBookDamageType", n));
    // 纠察官、突击者的额外射击只选中标记。弩手、术师的二次过滤器 3
    // 优先标记并在最后按嘲讽等级重排。裂兽仅有 Combat。
    let only_neutral = matches!(
        id,
        "enemy_1107_uoffcr" | "enemy_1107_uoffcr_2" | "enemy_1111_ucommd" | "enemy_1111_ucommd_2"
    );
    let melee_projectile = matches!(id, "enemy_1110_uamord" | "enemy_1110_uamord_2");
    let range = if only_neutral { 1.2 } else { fields.radius() };
    ensure!(
        damage == Some(if melee_projectile { "MAGIC" } else { "PHYSIC" })
            && fields
                .layers
                .iter()
                .all(|r| r.records("TalentBlackboard").next().is_none())
            && (method != 2 || range.is_finite() && range > 0.)
            && only_neutral
                == book.records("AbilityList").any(|v| {
                    v.i64("TextFormat") == Some(0)
                        && v.str("Text") == Some("可使用远程武器攻击<乌萨斯平民>与<斗士塔露拉>")
                }),
        "unsupported_neutral_guard_override"
    );
    Ok(Some(NeutralRule::Guard {
        only_neutral,
        range,
        windup,
        melee_windup,
        projectile_speed: (range > 0.).then_some(10.),
        melee_projectile,
        block,
    }))
}
