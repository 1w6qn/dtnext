use super::*;
use crate::roster::timing::{Playback, Reset, enemy::Attack};

#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Originium {
    Storm(Storm),
    Beacon,
    Soldier,
    Chimera { damage: i32, sp: f32 },
    Bug,
    Carrier { speed_delta: f32, duration: u32 },
    Shroud,
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Storm {
    pub radius: f32,
    pub radius_step: f32,
    pub max_radius: f32,
    pub damage: i32,
    pub damage_step: i32,
    pub max_damage: i32,
    pub sp: f32,
}

impl Storm {
    fn read(fields: &Definition<'_>) -> Option<Self> {
        let points = |key| {
            let n = fields.talent(key)?;
            (n.fract() == 0. && n > 0. && n < i32::MAX as f32).then_some(n as i32)
        };
        let storm = Self {
            radius: fields.talent("StormAura.range_radius")?,
            radius_step: fields.talent("StormAura.radius_step")?,
            max_radius: fields.talent("StormAura.max_radius")?,
            damage: points("StormAura.damage")?,
            damage_step: points("StormAura.damage_step")?,
            max_damage: points("StormAura.max_damage")?,
            sp: fields.talent("StormAura.sp_recover_ratio")?,
        };
        (storm.radius > 0.
            && storm.radius_step > 0.
            && storm.radius <= storm.max_radius
            && storm.damage <= storm.max_damage
            && (-1. ..=0.).contains(&storm.sp))
        .then_some(storm)
    }
}

fn profile(id: &str, f: &Definition<'_>, book: Record<'_>) -> Option<Originium> {
    let prefab = f.outer("PrefabKey")?.str("MValue")?;
    let inline_bug = id == "enemy_1424_lrboom_3" && prefab == "enemy_1424_lrboom";
    if (prefab != id && !inline_bug) || f.outer_integer("Motion", 0) != 0 {
        return None;
    }
    let damage = book.list("DamageType")?;
    if matches!(prefab, "enemy_1426_lrthef" | "enemy_1426_lrthef_2")
        && f.outer_integer("ApplyWay", -1) == 0
        && f.int("Atk", -1) == 0
        && damage.len() == 1
        && damage.i64(0) == Some(3)
    {
        let speed_delta = f.talent("ModeCtrl.move_speed")?;
        let duration = frames(f.talent("ModeCtrl.move_speed_duration")?).ok()?;
        return (speed_delta < 0. && duration > 0 && f.float("MoveSpeed", 0.) + speed_delta >= 0.1)
            .then_some(Originium::Carrier {
                speed_delta,
                duration,
            });
    }
    if damage.i64(0) != Some(0) {
        return None;
    }
    let mixed = damage.len() == 2 && damage.i64(1) == Some(1);
    match (prefab, f.outer_integer("ApplyWay", -1)) {
        ("enemy_1422_lrsldr" | "enemy_1422_lrsldr_2", 1) if mixed => Some(Originium::Soldier),
        ("enemy_1424_lrboom" | "enemy_1424_lrboom_2", 1) if damage.len() == 1 => {
            Some(Originium::Bug)
        }
        ("enemy_1425_lrcmra" | "enemy_1425_lrcmra_2", 1) if mixed => {
            // triggerAnim 由天赋直接触发，表内的 9999 秒并非实际施法周期。
            let trigger = f.entry("Skills", "PrefabKey", "triggerAnim")?;
            if trigger.i64("SpCost")? != 0 || trigger.records("Blackboard").next().is_some() {
                return None;
            }
            let damage = f.talent("OrigAura.damage")?;
            let sp = f.talent("OrigAura.sp_recover_ratio")?;
            (damage.fract() == 0.
                && damage > 0.
                && damage < i32::MAX as f32
                && (-1. ..=0.).contains(&sp)
                && f.talent("AtkBoost.atk")? == 0.)
                .then_some(Originium::Chimera {
                    damage: damage as i32,
                    sp,
                })
        }
        ("enemy_1427_lrnazg" | "enemy_1427_lrnazg_2", 2)
            if damage.len() == 1 && f.radius() > 0. =>
        {
            Some(Originium::Shroud)
        }
        _ => None,
    }
}

pub(super) fn bind(
    pkg: &Package,
    id: &str,
    fields: &Definition<'_>,
    book: Option<Record<'_>>,
    out: &mut abilities::Parsed,
) {
    if !id.starts_with("enemy_142") || !faction::verified_release(pkg) {
        return;
    }
    // 风暴、信标均不入图鉴，不能依赖 DamageType 来识别。
    if matches!(id, "enemy_1420_lrmm" | "enemy_1421_lrchld") {
        let gaps = &mut out.gaps;
        if fields.outer("PrefabKey").and_then(|v| v.str("MValue")) != Some(id) {
            gaps.insert("unknown_storm_or_beacon_prefab".into());
            return;
        }
        if id == "enemy_1421_lrchld" {
            out.special.originium = Some(Originium::Beacon);
        } else if let Some(storm) = Storm::read(fields) {
            out.special.originium = Some(Originium::Storm(storm));
            for key in [
                "damage",
                "damage_step",
                "max_damage",
                "range_radius",
                "max_radius",
                "radius_step",
                "sp_recover_ratio",
            ] {
                gaps.remove(&format!("talent_not_simulated:StormAura.{key}"));
            }
            gaps.insert("storm_collision_boundary_and_growth_timing_unverified".into());
            gaps.insert("storm_trace_path_and_multiple_beacons_unverified".into());
        } else {
            gaps.insert("storm_aura_parameters_unavailable".into());
        }
        return;
    }
    let Some(book) = book else { return };
    let Some(rule) = profile(id, fields, book) else {
        return;
    };
    out.special.originium = Some(rule);
    let gaps = &mut out.gaps;
    gaps.remove("ambiguous_enemy_damage");
    match rule {
        Originium::Storm(_) | Originium::Beacon => unreachable!(),
        Originium::Soldier => {}
        Originium::Chimera { .. } => {
            for key in [
                "OrigAura.sp_recover_ratio",
                "OrigAura.damage",
                "AtkBoost.atk",
            ] {
                gaps.remove(&format!("talent_not_simulated:{key}"));
            }
            gaps.remove("skill_not_simulated:triggerAnim");
            gaps.insert("originium_chimera_cast_end_and_aura_boundary_unverified".into());
        }
        Originium::Bug => {
            // enm_pfb_16 的 Boom 引用 projectile_lrboom。到达时才检测碰撞，寿命 1 秒。
            if let Some(scale) = fields.talent("Boom.atk_scale").filter(|v| *v > 0.) {
                out.special.boom = Some(Boom {
                    delay: FPS,
                    radius: 1.3,
                    scale,
                    cold: 0,
                });
                gaps.remove("talent_not_simulated:Boom.atk_scale");
            } else {
                gaps.insert("originium_bug_explosion_scale_unavailable".into());
            }
            gaps.insert("originium_bug_silence_and_projectile_timing_unverified".into());
        }
        Originium::Shroud => {
            // 两种模式的 Selector 均未开启 _limitTargetNum。
            out.targets = u8::MAX;
            gaps.insert("originium_shroud_overlapping_targets_and_impact_delay_unverified".into());
        }
        Originium::Carrier { .. } => {
            out.unblockable = true;
            gaps.remove("talent_not_simulated:ModeCtrl.move_speed");
            gaps.remove("talent_not_simulated:ModeCtrl.move_speed_duration");
            gaps.insert("beacon_carrier_hit_event_and_slow_refresh_unverified".into());
            gaps.insert("beacon_pickup_and_drop_not_simulated".into());
        }
    }
    for (index, entry) in book.record_positions("AbilityList") {
        let covered = match (rule, entry.str("Text")) {
            (Originium::Bug, Some("会被活性源石风暴吞噬并使其增幅"))
            | (Originium::Soldier, Some("位于源石污染区内时，攻击造成法术伤害"))
            | (Originium::Carrier { .. }, Some("不可阻挡，受到伤害时移动速度降低"))
            | (
                Originium::Chimera { .. },
                Some(
                    "受源石污染区或活性源石风暴影响后会在自身周围持续生成源石污染区，并且攻击转为造成法术伤害",
                ),
            )
            | (
                Originium::Shroud,
                Some(
                    "攻击对自身周围所有单位造成物理伤害"
                    | "位于源石污染区和活性源石风暴内时，攻击对自身周围及位于源石污染区内和活性源石风暴内的所有我方单位造成物理伤害",
                ),
            ) => true,
            (Originium::Bug, Some("死亡时对周围我方单位造成物理伤害，并生成源石污染区")) => {
                out.special.boom.is_some()
            }
            _ => false,
        };
        if covered {
            gaps.remove(&format!("handbook_ability_not_simulated:{index}"));
        }
    }
}

impl Enemy {
    pub(crate) fn shroud_attack(&self) -> Option<Attack> {
        // enm_art_16 的两个变体均在第 13/43 帧发射 projectile_enemy_lrnazg。
        matches!(self.abilities.originium, Some(Originium::Shroud)).then_some(Attack {
            attack: 13. / 30.,
            playback: Some(Playback {
                duration: 43. / 30.,
                max_scale: Some(1.),
                reset: Reset::HalfFrame,
            }),
            projectile_speed: Some(18.),
            projectile_arc: None,
            projectile_required: true,
        })
    }
}
