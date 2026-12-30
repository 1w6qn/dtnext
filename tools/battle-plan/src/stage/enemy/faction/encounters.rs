use super::{Definition, Package, Record, Result, SpecialFaction, ensure, has_skill};

pub(super) fn initial(
    pkg: &Package,
    id: &str,
    f: &Definition<'_>,
    row: Record<'_>,
) -> Result<Option<SpecialFaction>> {
    let training = || row.table("Options").and_then(|o| o.bool("IsTrainingLevel")) == Some(true);
    let includes = |key: &str| row.records("EnemyDbRefs").any(|r| r.str("Id") == Some(key));
    let not_count = || f.outer("NotCountInTotal").and_then(|r| r.bool("MValue"));
    let no_abilities = || {
        f.layers.iter().all(|r| {
            r.records("Skills").next().is_none() && r.records("TalentBlackboard").next().is_none()
        })
    };
    let view = || f.outer("ViewRadius").and_then(|r| r.f32("MValue"));
    let method = f.outer_integer("ApplyWay", -1);
    let motion = f.outer_integer("Motion", -1);
    let life = f.outer_integer("LifePointReduce", -1);
    let role = match (id, method, motion, life) {
        // enm_pfb_18 的 dusk_c[flag] 常驻 [3,8,5]。攻击动作由 NeverTrigger 控制。
        ("enemy_1518_dusk", 2, 0, 0)
            if f.int("Atk", -1) == 500 && f.radius() == 2.5 && no_abilities() =>
        {
            SpecialFaction {
                untargetable: true,
                immune_damage: true,
                unblockable: true,
                ..SpecialFaction::partial(&["dusk_scripted_attack_and_departure_not_simulated"])
            }
        }
        // 同包的 invincibleAndBlockFree 常驻 [5,3]。detectAll 另有独立的切换触发器。
        ("enemy_1540_wdncr", 2, 0, 0)
            if f.float("AttackSpeed", -1.) == 0. && has_skill(f, "detectAll") =>
        {
            SpecialFaction {
                untargetable: true,
                immune_damage: true,
                unblockable: true,
                ..SpecialFaction::partial(&[
                    "wdncr_detection_attack_and_disguise_switch_not_simulated",
                ])
            }
        }
        // enm_pfb_27 的惘核有远程攻击和自爆。只处理剧情将伤害和扣点都改为零的定义。
        ("enemy_10128_fearpj", 2, 1, 0)
            if training()
                && includes("enemy_3011_dyegrd")
                && includes("enemy_3010_mcreep_a")
                && f.int("Atk", -1) == 0
                && not_count() == Some(true)
                && f.radius() == 1. =>
        {
            SpecialFaction::partial(&["fearpj_suicide_and_miner_fear_not_simulated"])
        }
        // enm_pfb_0 与 enm_pfb_24 的关内别名仍有物理 _combat，但均无 _attack。
        ("enemy_10031_cnvsld_a", 0, 0, 0)
            if training()
                && includes("enemy_10041_cnvfire")
                && not_count() == Some(false)
                && no_abilities()
                && f.int("Atk", -1) == 300 =>
        {
            SpecialFaction {
                invisible: true,
                blocked_melee: true,
                ..SpecialFaction::partial(&[
                    "carnival_invisibility_toggle_not_simulated",
                    "melee_trigger_with_no_apply_way_unverified",
                ])
            }
        }
        ("enemy_7016_shushu_1", 0, 0, 1)
            if not_count() == Some(true)
                && f.int("Atk", -1) == 400
                && f.talent("1.atk") == Some(600.)
                && f.talent("1.max_stack_cnt") == Some(10.) =>
        {
            SpecialFaction {
                blocked_melee: true,
                ..SpecialFaction::partial(&[
                    "shushu_nearby_attack_stacks_not_simulated",
                    "melee_trigger_with_no_apply_way_unverified",
                ])
            }
        }
        // enm_pfb_8 的 Walk 只有物理接战。石像的自缚和飞行形态的法术攻击均不属于初始模式。
        ("enemy_1172_dugago", 3, 0, 1)
            if view() == Some(1.6)
                && f.talent("stone.duration") == Some(10.)
                && f.talent("refracting.magic_resistance") == Some(70.) =>
        {
            SpecialFaction {
                blocked_melee: true,
                ..SpecialFaction::partial(&["dugago_stone_rebirth_and_flying_attack_not_simulated"])
            }
        }
        // enm_pfb_24 的 Walk 普攻为 NeverTrigger，反击和飞行技能依赖受击追踪。
        ("enemy_7010_bldrgn", 3, 0, -1)
            if f.outer("LifePointReduce").is_none()
                && view() == Some(3.)
                && f.talent("TraceTime.duration") == Some(20.)
                && has_skill(f, "Fly")
                && has_skill(f, "Walk") =>
        {
            SpecialFaction::partial(&["bldrgn_retaliation_flight_and_burning_not_simulated"])
        }
        // enm_pfb_33 的 [22,21] 是自缚与元素免疫。可被选中，常规受伤时取消修改器。
        // _attack 只选 enemy_shsgzd_mark，接触后触发对方技能并自毁，不攻击干员。
        ("enemy_2142_shsggd", 0, 0, 0)
            if not_count() == Some(true) && no_abilities() && f.int("MaxHp", 0) == 100000 =>
        {
            SpecialFaction {
                rooted: true,
                unblockable: true,
                immune_damage: true,
                element_immune: true,
                ..SpecialFaction::partial(&[
                    "shsggd_uncancellable_and_special_damage_unverified",
                    "shsggd_contact_displacement_and_exit_reward_not_simulated",
                ])
            }
        }
        // enm_pfb_20 的 RO4DLC2BounceEnemy [22,2,3] 不走普通路线，运动由碰撞脚本接管。
        ("enemy_2094_skzamb", 0, 0, 0)
            if not_count() == Some(true)
                && f.talent("physic.direction") == Some(1.)
                && f.talent("physic.restitution_factor") == Some(1.) =>
        {
            SpecialFaction {
                rooted: true,
                can_exit: false,
                unblockable: true,
                untargetable: true,
                ..SpecialFaction::partial(&[
                    "skzamb_bounce_collision_and_seal_not_simulated",
                    "skzamb_owner_death_removal_not_simulated",
                ])
            }
        }
        // enm_pfb_23 的 Default 和 Skill 只有 EmptyActiveAbility，均无 _combat。
        ("enemy_5502_arcthf", 0, 0, 1)
            if has_skill(f, "score")
                && f.talent("trigger.hp_ratio") == Some(-0.5)
                && f.talent("trigger.value") == Some(10000.) =>
        {
            SpecialFaction {
                unblockable: true,
                ..SpecialFaction::partial(&["arcthf_hp_score_and_sprint_not_simulated"])
            }
        }
        // 展馆关内的吉兆飞鳞初始近地悬浮，Fly、Fly2 的空攻击都由 NeverTrigger 驱动。
        ("enemy_10045_parrot", 0, 0, 1)
            if f.talent("Passive.init_fish_level") == Some(1.)
                && f.talent("M0SpeedUp.duration") == Some(5.)
                && f.talent("M0SpeedUp.move_speed") == Some(3.) =>
        {
            SpecialFaction {
                unblockable: true,
                ..SpecialFaction::partial(&[
                    "parrot_hover_targeting_and_landing_not_simulated",
                    "parrot_speed_boost_and_carried_enemy_not_simulated",
                ])
            }
        }
        _ => return Ok(None),
    };
    let prefab = match id {
        "enemy_10031_cnvsld_a" => "enemy_10031_cnvsld",
        "enemy_7016_shushu_1" => "enemy_7016_shushu",
        _ => id,
    };
    ensure!(
        f.outer("PrefabKey").and_then(|v| v.str("MValue")) == Some(prefab)
            && f.float("MoveSpeed", 0.) > 0.,
        "unsupported_encounter_override"
    );
    f.known_hostile(f.handbook(pkg, id), false)?;
    Ok(Some(role))
}
