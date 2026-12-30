use super::Definition;
use anyhow::{Result, ensure};
use dtnext_data::{Package, Record};

mod encounters;

pub(crate) struct SpecialFaction {
    pub untargetable: bool,
    pub immune_damage: bool,
    pub invisible: bool,
    pub element_immune: bool,
    pub blocked_melee: bool,
    pub unblockable: bool,
    pub rooted: bool,
    pub can_exit: bool,
    pub immortal: bool,
    pub one_per_hit: bool,
    pub gaps: Vec<String>,
}

impl SpecialFaction {
    fn partial(gaps: &[&str]) -> Self {
        Self {
            untargetable: false,
            immune_damage: false,
            invisible: false,
            element_immune: false,
            blocked_melee: false,
            unblockable: false,
            rooted: false,
            can_exit: true,
            immortal: false,
            one_per_hit: false,
            gaps: gaps.iter().map(|s| (*s).to_owned()).collect(),
        }
    }
}

// enm_pfb_1 的引线火焰在移动和停止时均无普通攻击。_1、_2 是关卡内覆盖，
// 共用 Talents/passive 的 [5, 3, 2, 15, 8]，进入停驻后另有技力光环。
fn fuse(fields: &Definition<'_>) -> Result<SpecialFaction> {
    ensure!(
        fields.outer_integer("Motion", -1) == 0
            && fields.int("Atk", -1) == 0
            && fields
                .outer("Description")
                .and_then(|r| r.nonempty_str("MValue"))
                .is_none()
            && fields.talent("moveAura.sp_ratio") == Some(0.)
            && fields.talent("stopAura.sp") == Some(1.)
            && fields.talent("stopAura.interval") == Some(4.)
            && fields.talent("stopAura.sp_ratio") == Some(1.),
        "unsupported_special_target_override"
    );
    Ok(SpecialFaction {
        untargetable: true,
        immune_damage: true,
        unblockable: true,
        ..SpecialFaction::partial(&[
            "fuse_motion_and_stop_not_simulated",
            "fuse_sp_aura_not_simulated",
        ])
    })
}

// enm_pfb_29 的两型气球在 Passive 上只有孤立、禁疗 [15, 7]。
// 不受我方攻击来自本体说明，不能据此把地形等其他伤害也改成免疫。
fn balloon(pkg: &Package, id: &str, fields: &Definition<'_>) -> Result<SpecialFaction> {
    let declared = fields.handbook(pkg, id).is_some_and(|book| {
        book.records("AbilityList")
            .map(|v| (v.i64("TextFormat"), v.str("Text")))
            .eq([
                (Some(0), Some("飞行单位")),
                (Some(0), Some("不计入歼灭数")),
                (Some(0), Some("处于“可浮空区块”时，提供1层浮力")),
            ])
    });
    ensure!(
        declared
            && fields.outer_integer("Motion", -1) == 1
            && fields.int("Atk", -1) == 0
            && fields.talent("Passive.force") == Some(1.)
            && fields.outer("Description").and_then(|r| r.str("MValue"))
                == Some(
                    "<@eb.key>【飞行单位】</>不受我方攻击且不计入歼灭数；处于“可浮空区块”时，<@eb.key>提供1层浮力</>"
                ),
        "unsupported_special_target_override"
    );
    Ok(SpecialFaction {
        untargetable: true,
        immune_damage: false,
        unblockable: true,
        ..SpecialFaction::partial(&[
            "balloon_buoyancy_not_simulated",
            "balloon_enemy_targeting_and_damage_not_simulated",
            "balloon_isolation_and_heal_free_not_simulated",
        ])
    })
}

// 部分关卡直接内嵌数据，引用 ID 与实际预制体不同。仅接受已核对的对应关系。
fn observed_prefab(id: &str) -> Option<&str> {
    Some(match id {
        "enemy_1105_tyokai_a"
        | "enemy_1105_tyokai_b"
        | "enemy_1105_tyokai_c"
        | "enemy_1105_tyokai_2_b"
        | "enemy_1105_tyokai_2_c"
        | "enemy_1105_tyokai_2_d" => "enemy_1105_tyokai",
        "enemy_1105_tyokai_2a" => "enemy_1105_tyokai_2",
        "enemy_1106_byokai_b" => "enemy_1106_byokai",
        "enemy_3005_lpeopl_2_b" => "enemy_3005_lpeopl_2",
        "enemy_10060_cjbfod_b" => "enemy_10060_cjbfod",
        "enemy_1105_tyokai"
        | "enemy_1105_tyokai_2"
        | "enemy_1106_byokai"
        | "enemy_10040_cnvbln"
        | "enemy_10040_cnvbln_2"
        | "enemy_10015_sgbird"
        | "enemy_10015_sgbird_2"
        | "enemy_1432_lrccon"
        | "enemy_1432_lrccon_2"
        | "enemy_1351_yhhshp"
        | "enemy_1420_lrmm"
        | "enemy_10072_mpprhd"
        | "enemy_1334_ristar"
        | "enemy_10059_cjgfod"
        | "enemy_10060_cjbfod"
        | "enemy_3005_lpeopl"
        | "enemy_3005_lpeopl_2" => id,
        _ => return None,
    })
}

fn observed(fields: &Definition<'_>, prefab: &str) -> Result<SpecialFaction> {
    // 异常效果 3 不可阻挡、5 无敌、6 不死、13 束缚、22 自缚相互独立。
    // 进门扣分、是否计入待处理目标仍由战斗定义和每次出场标志决定。
    let motion = fields.outer_integer("Motion", -1);
    let method = fields.outer_integer("ApplyWay", -1);
    let ignored = fields
        .outer("NotCountInTotal")
        .and_then(|v| v.bool("MValue"));
    let skills: &[&str] = match prefab {
        "enemy_1351_yhhshp" => &["Boom_enemy", "Boom_ally"],
        "enemy_10072_mpprhd" => &["GrabBegin", "GrabEnd", "Click", "Angry"],
        "enemy_1334_ristar" => &["RistarBoom", "CloseAttack", "CloseAttack2"],
        _ => &[],
    };
    let actual = fields.layers.iter().flat_map(|r| r.records("Skills"));
    ensure!(
        fields.float("MoveSpeed", 0.) > 0.
            && actual
                .clone()
                .all(|s| s.str("PrefabKey").is_some_and(|k| skills.contains(&k)))
            && skills
                .iter()
                .all(|key| actual.clone().any(|s| s.str("PrefabKey") == Some(*key)))
            && fields
                .layers
                .iter()
                .flat_map(|r| r.records("TalentBlackboard"))
                .all(|v| v
                    .str("Key")
                    .is_some_and(|k| !k.eq_ignore_ascii_case("dead.value")))
            && (fields.outer_integer("LifePointReduce", -1) == 0
                || (prefab == "enemy_10072_mpprhd" && fields.outer("LifePointReduce").is_none())),
        "unsupported_special_target_override"
    );
    let mut result = match prefab {
        // enm_pfb_0/1/6。节日气球的 15 是同阵营不可选，仍可被我方击破。
        "enemy_1105_tyokai"
        | "enemy_1105_tyokai_2"
        | "enemy_1106_byokai"
        | "enemy_10040_cnvbln"
        | "enemy_10040_cnvbln_2"
        | "enemy_10015_sgbird"
        | "enemy_10015_sgbird_2" => {
            ensure!(
                method == 0 && motion == 1,
                "unsupported_special_target_override"
            );
            let gap = match prefab {
                "enemy_1105_tyokai" | "enemy_1105_tyokai_2" => "drone_loot_not_simulated",
                "enemy_1106_byokai" => "drone_death_buff_not_simulated",
                "enemy_10040_cnvbln" | "enemy_10040_cnvbln_2" => {
                    "carnival_launcher_heal_not_simulated"
                }
                _ => "crystal_drop_and_self_damage_not_simulated",
            };
            return Ok(SpecialFaction {
                unblockable: true,
                ..SpecialFaction::partial(&[gap])
            });
        }
        // enm_pfb_16 的本体有自缚与不可阻挡。普通型的初始无敌来自 ApplyMark，
        // 演出型由常驻 Passive 直接提供，后者没有运输阶段。
        "enemy_1432_lrccon" | "enemy_1432_lrccon_2" if method == 1 && motion == 0 => {
            SpecialFaction {
                rooted: true,
                untargetable: true,
                immune_damage: true,
                ..SpecialFaction::partial(if prefab == "enemy_1432_lrccon" {
                    &["cocoon_lock_transport_and_release_not_simulated"]
                } else {
                    &[]
                })
            }
        }
        // enm_pfb_14 的 [8,5,13] 不含 BLOCK_FREE，但 Default._combat 为空。
        // PRTS《游戏数据基础》阻挡条目：没有绑定阻挡攻击的敌人也无法被阻挡。
        "enemy_1351_yhhshp"
            if fields.outer("ApplyWay").is_none()
                && (fields.outer("Motion").is_none() || motion == 1) =>
        {
            SpecialFaction {
                rooted: true,
                untargetable: true,
                immune_damage: true,
                ..SpecialFaction::partial(&["steam_reveal_and_explosion_not_simulated"])
            }
        }
        // enm_pfb_16 的风暴不能进门，近战无法接战，伤害由 StormAura 触发。
        "enemy_1420_lrmm"
            if method == 1 && motion == 0 && fields.talent("StormAura.damage").is_some() =>
        {
            SpecialFaction {
                can_exit: false,
                untargetable: true,
                immune_damage: true,
                ..SpecialFaction::partial(&[])
            }
        }
        "enemy_10072_mpprhd" if fields.outer("ApplyWay").is_none() && motion == 1 => {
            SpecialFaction {
                can_exit: false,
                immortal: true,
                untargetable: true,
                immune_damage: true,
                ..SpecialFaction::partial(&["pointer_grab_click_and_anger_not_simulated"])
            }
        }
        "enemy_1334_ristar" if method == 0 && motion == 0 => SpecialFaction {
            immortal: true,
            ..SpecialFaction::partial(&[
                "debris_collision_and_star_stacks_not_simulated",
                "debris_phase_change_and_explosion_not_simulated",
            ])
        },
        // 同一脚本下饮啄为中立，无谓为敌方，后者才进入我方普通索敌。
        "enemy_10059_cjgfod" | "enemy_10060_cjbfod" if method == 0 && motion == 0 => {
            let neutral = prefab == "enemy_10059_cjgfod";
            ensure!(
                fields.int("MaxHp", 0) == if neutral { 5 } else { 15 },
                "unsupported_stove_hit_count"
            );
            let mut food = SpecialFaction {
                untargetable: neutral,
                one_per_hit: true,
                ..SpecialFaction::partial(&[
                    "stove_tracking_and_absorption_not_simulated",
                    "stove_food_replacement_not_simulated",
                ])
            };
            if neutral {
                food.gaps
                    .push("stove_food_enemy_targeting_not_simulated".into());
            }
            food
        }
        // 修道院居民的 mark_neutral[lpeopl] 为 [3,5]。惶惶不安造成独立流血，
        // 无敌不等于免除这一机制，局部定义还可单独将 Fear.value 覆盖为零。
        "enemy_3005_lpeopl" | "enemy_3005_lpeopl_2"
            if method == 0
                && motion == i64::from(prefab == "enemy_3005_lpeopl_2")
                && matches!(fields.talent("Fear.value"), Some(-1. | 0.))
                && fields.talent("Fear.dec_blood") == Some(15.) =>
        {
            SpecialFaction {
                can_exit: false,
                untargetable: true,
                immune_damage: true,
                ..SpecialFaction::partial(&[
                    "resident_fear_bleed_and_death_penalty_not_simulated",
                    "resident_movement_and_calm_not_simulated",
                ])
            }
        }
        _ => anyhow::bail!("unsupported_special_target_override"),
    };
    ensure!(ignored == Some(true), "unsupported_special_target_count");
    result.unblockable = true;
    Ok(result)
}

pub(super) fn verified_release(pkg: &Package) -> bool {
    // 这些发布中使用的各组 battle/enm_pfb 资源已按内容标识核对。
    pkg.release.as_ref().is_some_and(|release| {
        release.client_version.as_deref() == Some("2.8.01")
            && matches!(
                release.res_version.as_deref(),
                Some(
                    "26-12-16-17-03-02-23582173"
                        | "26-12-17-13-47-37-69677923"
                        | "26-12-23-16-38-06-15908684"
                )
            )
    })
}

fn has_skill(fields: &Definition<'_>, name: &str) -> bool {
    fields.layers.iter().any(|layer| {
        layer
            .records("Skills")
            .any(|s| s.str("PrefabKey") == Some(name))
    })
}

// 仅补足预制体 _sideTypeIndex=1 的证据。混合伤害和技能仍由普通解析路径处理，
// 不能因图鉴未列出唯一伤害类型就把有普通攻击的对象改为无攻击的特殊物。
pub(super) fn identified_hostile(pkg: &Package, id: &str, fields: &Definition<'_>) -> bool {
    if !verified_release(pkg) {
        return false;
    }
    let Some(book) = fields.handbook(pkg, id) else {
        return false;
    };
    let Some(damage) = book.list("DamageType") else {
        return false;
    };
    let prefab = match id {
        "enemy_2001_duckmi_2" => "enemy_2001_duckmi",
        "enemy_1176_dusocr_1" => "enemy_1176_dusocr",
        _ => id,
    };
    if fields.outer("PrefabKey").and_then(|r| r.str("MValue")) != Some(prefab) {
        return false;
    }
    let method = fields.outer_integer("ApplyWay", -1);
    let motion = fields.outer_integer("Motion", -1);
    let life = fields.outer_integer("LifePointReduce", -1);
    let none = damage.len() == 1 && damage.i64(0) == Some(3);
    let mixed = damage.len() == 2 && damage.i64(0) == Some(0) && damage.i64(1) == Some(1);
    let no_block = || {
        book.records("AbilityList")
            .any(|r| r.i64("TextFormat") == Some(0) && r.str("Text") == Some("无法被阻挡"))
    };
    match (id, method, motion, life) {
        // enm_pfb_base_0 的 Default 只绑定空接战能力，飞行属性取自 Motion。
        ("enemy_1005_yokai", 0, 1, 1) => none && fields.int("Atk", -1) == 0,
        ("enemy_1026_aghost", 0, 0, 1) => none && no_block(),
        ("enemy_2001_duckmi" | "enemy_2001_duckmi_2", 0, 0, 0) => {
            none && no_block() && matches!(fields.talent("run.attack@move_speed"), Some(3. | 4.))
        }
        ("enemy_6001_trsgst", 0, 0, 0) => {
            none && no_block() && fields.talent("DeathRattle.range_num") == Some(3.)
        }
        ("enemy_10002_trtrsl" | "enemy_10002_trtrsl_2", 0, 0, 0) => {
            none && has_skill(fields, "Shine") && has_skill(fields, "ShineEx")
        }
        ("enemy_10003_trwlpl" | "enemy_10003_trwlpl_2", 0, 0, 1) => {
            none && fields.int("Atk", -1) == 0
                && ["Devour", "Eat", "InitEat"]
                    .iter()
                    .all(|k| has_skill(fields, k))
        }
        // 初始禁锢不攻击；解放后的两目标法术攻击仍由独立模式控制。
        ("enemy_1120_vofwiz" | "enemy_1120_vofwiz_2", 0, 0, 1) => {
            none && fields.talent("confinement.times") == Some(4.)
                && fields.talent("liberty.attack@max_target") == Some(2.)
        }
        ("enemy_1164_bmbmot" | "enemy_1164_bmbmot_2" | "enemy_1164_bmbmot_3", 0, 0, 1) => {
            damage.len() == 1
                && damage.i64(0) == Some(0)
                && fields.talent("Boom.atk_scale") == Some(2.)
                && fields.talent("Boom.ep_damage_ratio") == Some(1.7)
        }
        ("enemy_1176_dusocr" | "enemy_1176_dusocr_2", 0, 0, 1)
        | ("enemy_1176_dusocr_1", -1, 0, -1) => {
            none && fields.int("Atk", -1) == 0
                && has_skill(fields, "SummonFireBall")
                && has_skill(fields, "SummonFireBall2")
                && (id != "enemy_1176_dusocr_1"
                    || (fields.outer("LifePointReduce").is_none()
                        && fields.outer("ApplyWay").is_none()
                        && fields
                            .outer("NotCountInTotal")
                            .and_then(|r| r.bool("MValue"))
                            == Some(true)))
        }
        ("enemy_1321_wdarft" | "enemy_1321_wdarft_2", 0, 1, 1) => {
            none && has_skill(fields, "BornBugs")
        }
        ("enemy_1430_lrrook" | "enemy_1430_lrrook_2", 0, 1, 1) => {
            none && fields.talent("takeDmg.damage_scale") == Some(0.05)
        }
        ("enemy_1096_ccwitch" | "enemy_1096_ccwitch_2", 2, 0, 1) => {
            mixed
                && fields.talent("combat.attack@ccwitch_rage_attack.atk_scale") == Some(4.)
                && matches!(fields.talent("Def.def"), Some(200. | 300.))
        }
        ("enemy_1431_lrmzrd" | "enemy_1431_lrmzrd_2", 1, 0, 1) => {
            mixed && has_skill(fields, "summonFireball")
        }
        _ => false,
    }
}

fn replaces_weak_node(row: Record<'_>) -> bool {
    row.records("Runes").any(|r| {
        r.str("Key") == Some("env_system_new")
            && r.i64("DifficultyMask") == Some(15)
            && r.i64("BuildableMask") == Some(3)
            && r.i64("ProfessionMask") == Some(1023)
            && r.records("Blackboard")
                .map(|b| (b.str("Key"), b.str("ValueStr")))
                .eq([(Some("key"), Some("env_v060_mainline15_prtsCtrl"))])
    })
}

fn scripted(
    pkg: &Package,
    id: &str,
    fields: &Definition<'_>,
    row: Record<'_>,
) -> Result<Option<SpecialFaction>> {
    let method = fields.outer_integer("ApplyWay", -1);
    let motion = fields.outer_integer("Motion", -1);
    let life = fields.outer_integer("LifePointReduce", -1);
    let ignored = || {
        fields
            .outer("NotCountInTotal")
            .and_then(|r| r.bool("MValue"))
            == Some(true)
    };
    let result = match id {
        // 控制器的两种高度均将占位物替换为 trapSide=1 的 trap_227_mpweak。
        // 这里只排除占位物的敌方交互与离场，不把它算作已经创建的我方装置。
        "enemy_10082_mpweak" if replaces_weak_node(row) => {
            ensure!(
                fields.outer("ApplyWay").is_none()
                    && fields.outer("Motion").is_none()
                    && fields.outer("LifePointReduce").is_none()
                    && ignored()
                    && fields
                        .layers
                        .iter()
                        .all(|r| r.records("Skills").next().is_none()
                            && r.records("TalentBlackboard").next().is_none()),
                "unsupported_weak_node_override"
            );
            SpecialFaction {
                untargetable: true,
                immune_damage: true,
                unblockable: true,
                rooted: true,
                can_exit: false,
                ..SpecialFaction::partial(&[
                    "weak_node_device_replacement_and_occupancy_not_simulated",
                    "weak_node_skill_and_scheduler_removal_not_simulated",
                ])
            }
        }
        // enm_pfb_18 的 mark 常驻无敌、缴械和失衡免疫。无敌参与 isTargetFree，
        // 无 _combat 时 CheckBlockableWithoutCheckRange 仍会拒绝阻挡。NeverTrigger 禁用近战。
        "enemy_1555_lrking" if (method, motion, life) == (1, 0, 0) && ignored() => {
            ensure!(
                fields
                    .layers
                    .iter()
                    .all(|r| r.records("Skills").next().is_none()
                        && r.records("TalentBlackboard").next().is_none()),
                "unsupported_lrking_override"
            );
            SpecialFaction {
                untargetable: true,
                immune_damage: true,
                unblockable: true,
                ..SpecialFaction::partial(&["lrdead_mark_and_script_events_unverified"])
            }
        }
        // enemy_stormcoord[passive] 为 [3,22]，_canNotExit=1。锁血下限是满血，
        // enemy_stormcoord[lock_hp] 按最大生命值的 100% 锁血，仍可成为攻击目标。
        "enemy_1421_lrchld" if (method, motion, life) == (1, 0, 0) && ignored() => SpecialFaction {
            unblockable: true,
            rooted: true,
            can_exit: false,
            ..SpecialFaction::partial(&["beacon_displacement_and_pickup_not_simulated"])
        },
        "enemy_1211_msfsui" if (method, motion, life) == (0, 0, 0) => {
            ensure!(
                fields.int("MaxHp", 0) == 10
                    && fields.handbook(pkg, id).is_some_and(|book| book
                        .records("AbilityList")
                        .any(|r| r.i64("TextFormat") == Some(0)
                            && r.str("Text") == Some("需要10次伤害击倒"))),
                "unsupported_phosphor_hit_count"
            );
            SpecialFaction {
                unblockable: true,
                one_per_hit: true,
                ..SpecialFaction::partial(&["phosphor_boss_contact_not_simulated"])
            }
        }
        // Shield 和 Shield_Back 仅有空的 _attack，均未绑定 _combat。
        "enemy_2085_skzjxd" | "enemy_2085_skzjxd_2"
            if method == 0
                && fields.outer("Motion").is_none()
                && life == 0
                && has_skill(fields, "Show")
                && fields.talent("Weakness.damage_resistance") == Some(0.8)
                && fields.talent("ShowTrigger.interval") == Some(30.) =>
        {
            SpecialFaction {
                unblockable: true,
                ..SpecialFaction::partial(&[
                    "shield_facing_and_frontal_reduction_not_simulated",
                    "shield_motion_unspecified",
                ])
            }
        }
        // 落沙晶蹄兽的追踪半径较大，四种预制体在 Default、Run 均无阻挡攻击。
        "enemy_7004_xbdeer" | "enemy_7004_xbdeer_2" | "enemy_7063_xbchpy" | "enemy_7007_xbbird"
            if method == 0
                && motion == 0
                && life == i64::from(id == "enemy_7063_xbchpy")
                && fields.talent("Run.duration") == Some(10.)
                && fields.talent("Run.move_speed") == Some(5.)
                && fields.talent("TraceTile.range_radius")
                    == Some(if id == "enemy_7007_xbbird" { 6. } else { 4. }) =>
        {
            SpecialFaction {
                unblockable: true,
                ..SpecialFaction::partial(&["wildlife_flee_rest_and_drops_not_simulated"])
            }
        }
        // 无敌、定身仅存在于 Skill 模式，不能施加给出场时的 Default 模式。
        "enemy_7021_xbmoth"
            if (method, motion, life) == (0, 1, 1)
                && has_skill(fields, "Invincible")
                && has_skill(fields, "SkillCoolDown") =>
        {
            SpecialFaction {
                unblockable: true,
                ..SpecialFaction::partial(&["moth_hit_invulnerability_and_root_not_simulated"])
            }
        }
        // 当前阻挡者只有干员和召唤物。建筑等阻挡者不能套用此限制。
        "enemy_7018_scarab"
            if method == 0
                && fields.outer("Motion").is_none()
                && life == 1
                && has_skill(fields, "Boom")
                && fields.handbook(pkg, id).is_some_and(|book| {
                    book.records("AbilityList").any(|r| {
                        r.i64("TextFormat") == Some(0)
                            && r.str("Text")
                                == Some("无法被干员与召唤物阻挡；被阻挡后爆炸，并造成大额范围伤害")
                    })
                }) =>
        {
            SpecialFaction {
                unblockable: true,
                ..SpecialFaction::partial(&[
                    "scarab_non_operator_block_and_blast_not_simulated",
                    "scarab_motion_unspecified",
                ])
            }
        }
        // 哨兵的 Undeadable/Warn[6] 会在受击后切到 Normal，不是全程不死。
        "enemy_1073_dscout" | "enemy_1073_dscout_2"
            if (method, motion, life) == (0, 0, 1)
                && fields.talent("warn.hp_ratio") == Some(0.999)
                && has_skill(fields, "Awake") =>
        {
            SpecialFaction::partial(&[
                "scout_initial_death_protection_and_mode_switch_not_simulated",
                "scout_alarm_and_enemy_buffs_not_simulated",
            ])
        }
        _ => return Ok(None),
    };
    let expected = match id {
        "enemy_2085_skzjxd_2" => "enemy_2085_skzjxd",
        _ => id,
    };
    ensure!(
        fields.outer("PrefabKey").and_then(|r| r.str("MValue")) == Some(expected),
        "unsupported_special_target_override"
    );
    fields.known_hostile(fields.handbook(pkg, id), false)?;
    Ok(Some(result))
}

pub(super) fn classify(
    pkg: &Package,
    id: &str,
    fields: &Definition<'_>,
    row: Record<'_>,
) -> Result<Option<SpecialFaction>> {
    if !verified_release(pkg) {
        return Ok(None);
    }
    let prefab = fields.outer("PrefabKey").and_then(|row| row.str("MValue"));
    if let Some(expected) = observed_prefab(id) {
        ensure!(
            prefab == Some(expected),
            "unsupported_special_target_override"
        );
        return observed(fields, expected).map(Some);
    }
    if let Some(role) = scripted(pkg, id, fields, row)? {
        return Ok(Some(role));
    }
    if let Some(role) = encounters::initial(pkg, id, fields, row)? {
        return Ok(Some(role));
    }
    let passive = match id {
        "enemy_10041_cnvfire" | "enemy_10041_cnvfire_1" | "enemy_10041_cnvfire_2" => {
            Some("enemy_10041_cnvfire")
        }
        "enemy_10153_nsblon" | "enemy_10153_nsblon_2" => Some(id),
        _ => None,
    };
    if let Some(expected) = passive {
        ensure!(
            prefab == Some(expected)
                && fields.outer_integer("LifePointReduce", -1) == 0
                && fields.outer_integer("ApplyWay", -1) == 0
                && fields
                    .outer("NotCountInTotal")
                    .and_then(|v| v.bool("MValue"))
                    == Some(true)
                && fields.float("MoveSpeed", 0.) > 0.
                && fields
                    .layers
                    .iter()
                    .all(|layer| layer.records("Skills").next().is_none())
                && fields
                    .layers
                    .iter()
                    .flat_map(|layer| layer.records("TalentBlackboard"))
                    .all(|entry| entry
                        .str("Key")
                        .is_some_and(|key| !key.eq_ignore_ascii_case("dead.value"))),
            "unsupported_special_target_override"
        );
        return if expected == "enemy_10041_cnvfire" {
            fuse(fields)
        } else {
            balloon(pkg, id, fields)
        }
        .map(Some);
    }
    // 本地 PRTS 异常效果 450388：5 INVINCIBLE 与 3 BLOCK_FREE 各自独立。
    // 这四个敌方预制体的常驻 _buffs.attributes.abnormalFlags 均包含两者。
    // telex 来自 Talents/Invincible，embald 的 3 来自 CommonAbilities/BlockFree。
    let (skill, gaps): (&str, &[&str]) = match id {
        "enemy_1276_telex" => ("InfiniteAttack", &["infinite_attack_kill_not_simulated"]),
        "enemy_1115_embald" => (
            "BringDown",
            &[
                "bring_down_debuff_not_simulated",
                "invincibility_silence_interaction_unverified",
            ],
        ),
        "enemy_2036_syshop" => ("Spray", &["random_potion_spray_not_simulated"]),
        "enemy_2107_dycant" => (
            "Spray",
            &[
                "random_potion_spray_not_simulated",
                "note_and_transformation_not_simulated",
            ],
        ),
        _ => return Ok(None),
    };
    let declared = fields.handbook(pkg, id).is_some_and(|book| {
        book.records("AbilityList").any(|entry| {
            entry.i64("TextFormat") == Some(0)
                && entry.str("Text") == Some("无法被攻击、消失时不会扣除目标生命")
        })
    });
    ensure!(
        declared
            && has_skill(fields, skill)
            && prefab == Some(id)
            && fields.outer_integer("LifePointReduce", -1) == 0
            && fields.outer_integer("Motion", -1) == 0
            && fields.float("MoveSpeed", 0.) > 0.
            && (fields.outer_integer("ApplyWay", -1) == 0 || fields.int("Atk", -1) == 0),
        "unsupported_special_target_override"
    );
    Ok(Some(SpecialFaction {
        untargetable: true,
        immune_damage: true,
        unblockable: true,
        ..SpecialFaction::partial(gaps)
    }))
}
