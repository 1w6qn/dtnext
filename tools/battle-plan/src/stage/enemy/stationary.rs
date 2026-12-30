use super::Definition;
use anyhow::{Result, ensure};
use dtnext_data::Package;

pub(super) struct Stationary {
    pub attacks: bool,
    pub targets: Option<u8>,
    pub unblockable: bool,
    pub immune_damage: bool,
    pub element_immune: bool,
    pub untargetable: bool,
    pub can_exit: bool,
    pub gaps: Vec<String>,
}

pub(super) fn classify(
    pkg: &Package,
    id: &str,
    fields: &Definition<'_>,
) -> Result<Option<Stationary>> {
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
    let speed = fields.float("MoveSpeed", -1.);
    let boss = speed == 0.1
        && release.res_version.as_deref() == Some("26-12-23-16-38-06-15908684")
        && matches!(
            id,
            "enemy_1574_xdagt" | "enemy_1575_xdmon" | "enemy_1521_dslily" | "enemy_2018_csdoll"
        );
    let prefab = fields.outer("PrefabKey").and_then(|v| v.str("MValue"));
    let waiting = id.starts_with("enemy_10057_cjstel")
        && prefab == Some("enemy_10057_cjstel_2")
        && release.res_version.as_deref() == Some("26-12-23-16-38-06-15908684");
    if speed != 0. && !boss && !waiting {
        return Ok(None);
    }
    let motion = fields.outer_integer("Motion", -1);
    let method = fields.outer_integer("ApplyWay", -1);
    let ignored = fields
        .outer("NotCountInTotal")
        .and_then(|v| v.bool("MValue"));
    let life = fields.outer_integer("LifePointReduce", -1);
    let damage = fields
        .handbook(pkg, id)
        .and_then(|book| book.list("DamageType"))
        .filter(|types| types.len() == 1)
        .and_then(|types| types.i64(0))
        .and_then(|n| pkg.enum_name("enum__Torappu_EnemyHandBookDamageType", n));

    // PRTS 1319「阻挡」「空攻击」：未绑定 _combat 时无法被阻挡，空动作仍可参与阻挡。
    // 异常效果 18936 的自缚 22 和束缚 13 均不能单独证明缴械或免伤。
    let mut result = Stationary {
        attacks: false,
        targets: None,
        unblockable: true,
        immune_damage: false,
        element_immune: false,
        untargetable: false,
        can_exit: true,
        gaps: Vec::new(),
    };
    let (valid, skills, gaps): (bool, &[&str], &[&str]) = match id {
        // enm_pfb_1 的 Default/Ability0 自缚 [22]，Attack 同时绑定 _combat。
        // 仅待命期间不能离场，起飞后改用另一条分支路线。
        _ if waiting => {
            result.attacks = true;
            result.unblockable = false;
            result.can_exit = false;
            (
                motion == 0
                    && method == 2
                    && life == 1
                    && damage == Some("MAGIC")
                    && fields.radius() == 1.5
                    && fields.talent("Wait.duration").is_some_and(|t| t > 0.)
                    && fields.talent("Absorb.range_radius") == Some(0.7)
                    && fields.talent("Drop.range_radius") == Some(1.),
                &[],
                &[
                    "cjstel_activation_and_takeoff_not_simulated",
                    "cjstel_carry_route_and_delivery_not_simulated",
                ],
            )
        }
        // enm_pfb_28 /Talents/passive 的 [3,22,8]，根 _canNotExit=1。
        "enemy_1574_xdagt" if boss => {
            result.attacks = true;
            result.can_exit = false;
            (
                damage == Some("PHYSIC")
                    && life == 2
                    && fields.talent("reborn.duration") == Some(10.)
                    && fields.outer("RangeRadius").and_then(|v| v.f32("MValue")) == Some(-1.),
                &["p1_hurt", "p2_lock", "doom"],
                &[
                    "unbalance_immunity_not_simulated",
                    "xdagt_attack_range_and_cold_not_simulated",
                    "xdagt_rebirth_and_pair_phase_not_simulated",
                    "xdagt_doom_timeout_not_simulated",
                ],
            )
        }
        // 同包 xdmon 初始被动另有 [5,2]。Default 无普通攻击选择器，协同攻击由后续模式接管。
        "enemy_1575_xdmon" if boss => {
            result.can_exit = false;
            result.immune_damage = true;
            result.element_immune = true;
            result.untargetable = true;
            (
                damage == Some("MAGIC")
                    && life == 1
                    && fields.talent("p2_data.attack@freeze") == Some(7.)
                    && fields.outer("RangeRadius").and_then(|v| v.f32("MValue")) == Some(-1.),
                &["start", "p2_sheild", "aoe"],
                &[
                    "unbalance_immunity_not_simulated",
                    "xdmon_guard_and_linked_attacks_not_simulated",
                    "xdmon_invincibility_transition_and_scripted_removal_not_simulated",
                ],
            )
        }
        // enm_pfb_18、19 的 Unmove 常驻 [22,3]，均未设 _canNotExit。
        "enemy_1521_dslily" if boss => {
            result.attacks = true;
            result.targets = Some(2);
            (
                damage == Some("PHYSIC")
                    && life == 1
                    && fields.radius() == 99.
                    && fields.talent("epdamage.attack@ep_damage_ratio") == Some(0.2),
                &["Tidewater", "SummonTentac", "Doom"],
                &[
                    "dslily_highest_defense_priority_and_neural_damage_not_simulated",
                    "dslily_growth_and_summons_not_simulated",
                    "dslily_doom_timeout_not_simulated",
                ],
            )
        }
        "enemy_2018_csdoll" if boss => {
            result.attacks = true;
            result.targets = Some(2);
            (
                damage == Some("PHYSIC")
                    && life == 1
                    && fields.outer("RangeRadius").is_none()
                    && fields.talent("summon.csdoll_summon[1].duration") == Some(90.),
                &["shield", "Doom"],
                &[
                    "csdoll_attack_range_not_simulated",
                    "csdoll_shield_regeneration_and_summons_not_simulated",
                    "csdoll_doom_timeout_not_simulated",
                ],
            )
        }
        // enm_pfb_3：hlsttu_a[passive] 常驻 22，只有远程 Attack。
        "enemy_10091_hlsttu" | "enemy_10091_hlsttu_2" | "enemy_10091_hlsttu_3" => {
            let triple = id == "enemy_10091_hlsttu_3";
            let radius = if triple { 3.5 } else { 2.5 };
            result.attacks = true;
            if !triple {
                result
                    .gaps
                    .push("hlsttu_release_without_attack_event_unverified".into());
            }
            (
                motion == 0
                    && method == 2
                    && damage == Some("MAGIC")
                    && ignored == Some(true)
                    && fields.outer("LifePointReduce").is_none()
                    && fields.radius() == radius
                    && fields.talent("CircleShield.range_radius") == Some(radius)
                    && fields.talent("CircleShield.interval") == Some(1.)
                    && fields.talent("AttackTargetNum.attack@max_target") == triple.then_some(3.),
                &[],
                &["hlsttu_shield_aura_not_simulated"],
            )
        }
        // enm_pfb_18/29：Default 和 S1 均保留远程普攻，enemy_vtlionk_unmove 常驻 22。
        "enemy_1559_vtlionk" | "enemy_9032_aclionk" => {
            let chess = id == "enemy_9032_aclionk";
            result.attacks = true;
            if chess {
                result
                    .gaps
                    .push("aclionk_rectangular_hitbox_not_simulated".into());
            }
            (
                motion == 0
                    && method == 2
                    && damage == Some("PHYSIC")
                    && ignored == Some(false)
                    && life == if chess { 2 } else { 15 }
                    && fields.radius() == 3.4
                    && fields.talent("advance.hp_ratio") == Some(0.5),
                &["equip", "store", "storeA", "equipA", "Suicide"],
                &[
                    "lion_equipment_and_phase_not_simulated",
                    "lion_timeout_not_simulated",
                ],
            )
        }
        // enm_pfb_23：Ability0 常驻 13，远程用 NeverTrigger，近战绑定空动作。
        "enemy_6025_tinker" => {
            result.unblockable = false;
            (
                motion == 0
                    && fields.outer("ApplyWay").is_none()
                    && damage == Some("PHYSIC")
                    && ignored.is_none()
                    && life == 1
                    && fields.talent("halfHp.hp_ratio") == Some(0.6),
                &["SummonTechn", "EndTheGame", "Missile", "Mark"],
                &[
                    "tinker_missiles_and_summons_not_simulated",
                    "tinker_defense_phase_not_simulated",
                    "tinker_timeout_not_simulated",
                ],
            )
        }
        // enm_pfb_0：拾取前的本体仅有 7、22、15、2，无 5 无敌。
        "enemy_10028_vtswd" | "enemy_10029_vtshld" | "enemy_10030_vtwand" => {
            result.untargetable = true;
            (
                motion == 1
                    && method == 0
                    && damage == Some("NO_DAMAGE")
                    && ignored == Some(true)
                    && life == 0
                    && fields.talent("1.dynamic").is_some_and(|v| v > 0.),
                &[],
                &["equipment_pickup_activation_and_removal_not_simulated"],
            )
        }
        // enm_pfb_31：CheckAppear 的常驻效果为 2、5、22、20，两个模式均为 NeverTrigger。
        "enemy_10211_murad" => {
            result.untargetable = true;
            result.immune_damage = true;
            (
                motion == 1
                    && method == 0
                    && damage == Some("NO_DAMAGE")
                    && ignored == Some(true)
                    && life == 0
                    && fields.talent("CheckAppear.atk_scale") == Some(8.),
                &["HideRoundLaser", "RoundLaser", "LevelUp"],
                &[
                    "murad_laser_not_simulated",
                    "murad_reveal_retreat_and_sp_not_simulated",
                ],
            )
        }
        // enm_pfb_20：Apoptosis 常驻 22、2、5。仅覆盖显式不计入歼灭数的年代印痕。
        "enemy_2086_skzdwx" | "enemy_2087_skzdwy" | "enemy_2088_skzdwz" => {
            result.untargetable = true;
            result.immune_damage = true;
            (
                motion == 1
                    && fields.int("Atk", -1) == 0
                    && fields.outer("ApplyWay").is_none()
                    && ignored == Some(true)
                    && life == 0
                    && fields.talent("Apoptosis.element_damage") == Some(100.),
                &[],
                &["imprint_element_damage_and_removal_not_simulated"],
            )
        }
        _ => return Ok(None),
    };
    let matches_skills = if boss {
        // 首领的关卡层会重新声明部分技能，按最高生效层检查，不把覆盖当成额外施法。
        motion == 0
            && method == 2
            && ignored != Some(true)
            && fields.outer_integer("LevelType", -1) == 2
            && skills
                .iter()
                .all(|key| fields.entry("Skills", "PrefabKey", key).is_some())
    } else if id == "enemy_9032_aclionk"
        && release.res_version.as_deref() == Some("26-12-23-16-38-06-15908684")
    {
        // 自走棋 h07_06 与 h07_06_s 的技能覆盖逐项重述整组，分别校验每层。
        fields.layers.iter().enumerate().all(|(index, layer)| {
            let mut names = layer
                .records("Skills")
                .map(|skill| skill.str("PrefabKey"))
                .peekable();
            (index > 0 && names.peek().is_none()) || names.eq(skills.iter().copied().map(Some))
        })
    } else {
        fields
            .layers
            .iter()
            .flat_map(|layer| layer.records("Skills"))
            .map(|skill| skill.str("PrefabKey"))
            .eq(skills.iter().copied().map(Some))
    };
    ensure!(
        valid
            && matches_skills
            && (waiting || prefab == Some(id))
            && !fields
                .layers
                .iter()
                .flat_map(|layer| layer.records("TalentBlackboard"))
                .any(|row| row
                    .str("Key")
                    .is_some_and(|k| k.eq_ignore_ascii_case("dead.value"))),
        "unsupported_stationary_enemy_override"
    );
    result.gaps.extend(gaps.iter().map(|gap| (*gap).to_owned()));
    Ok(Some(result))
}
