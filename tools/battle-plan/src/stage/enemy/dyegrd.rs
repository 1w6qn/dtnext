use super::*;

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Dyegrd {
    pub decay_delay_seconds: f32,
    pub decay_period_seconds: f32,
    pub decay_ratio: f32,
    pub attack_radius: f32,
    pub attack_windup: u32,
    pub attack_cast: u32,
    pub skill_initial: u32,
    pub skill_cooldown: u32,
    pub skill_radius: f32,
    pub skill_scale: f32,
    pub skill_windup: u32,
    pub skill_cast: u32,
}

impl Dyegrd {
    pub(super) fn parse(
        pkg: &Package,
        id: &str,
        f: &Definition<'_>,
        row: Record<'_>,
    ) -> Result<Option<Self>> {
        if id != "enemy_3011_dyegrd" {
            return Ok(None);
        }
        ensure!(
            faction::verified_release(pkg)
                && pkg.release.as_ref().and_then(|r| r.res_version.as_deref())
                    == Some("26-12-23-16-38-06-15908684")
                && row.table("Options").and_then(|o| o.bool("IsTrainingLevel")) == Some(true)
                && ["enemy_3010_mcreep", "enemy_3010_mcreep_a"]
                    .iter()
                    .all(|&miner| {
                        row.records("EnemyDbRefs")
                            .any(|r| r.str("Id") == Some(miner))
                    })
                && f.layers.len() == 1
                && f.outer("PrefabKey").and_then(|r| r.str("MValue")) == Some(id)
                && f.outer_integer("ApplyWay", -1) == 3
                && f.outer_integer("Motion", -1) == 0
                && f.outer_integer("LifePointReduce", -1) == 0
                && !f
                    .outer("NotCountInTotal")
                    .and_then(|r| r.bool("MValue"))
                    .unwrap_or_default()
                && f.layers[0].records("Skills").count() == 1
                && f.layers[0].records("TalentBlackboard").count() == 2,
            "unsupported_dyegrd_override"
        );
        let cast = f
            .cast("AOE", ["range_radius", "damage_scale"])
            .context("missing_dyegrd_aoe")?;
        let [skill_radius, skill_scale] = cast.values;
        let delay = f
            .talent("DelayBloodDot.delay_duration")
            .context("missing_dyegrd_decay_delay")?;
        let ratio = f
            .talent("DelayBloodDot.hp_ratio")
            .context("missing_dyegrd_decay_ratio")?;
        ensure!(
            delay > 0.
                && ratio > 0.
                && ratio <= 1.
                && f.radius() > 0.
                && skill_radius > 0.
                && skill_scale > 0.,
            "invalid_dyegrd_parameters"
        );
        // enm_pfb_28 的两个 CircleRange 原半径分别为 0.5 和 1，均按各自的范围缩放。
        // enm_art_23 的 Attack02 / Skill_01 各有一个 OnAttack，时点与总长按原速 30 帧计。
        Ok(Some(Self {
            decay_delay_seconds: delay,
            decay_period_seconds: 1.,
            decay_ratio: ratio,
            attack_radius: 0.5 * f.radius(),
            attack_windup: 23,
            attack_cast: 56,
            skill_initial: cast.initial,
            skill_cooldown: cast.cooldown,
            skill_radius,
            skill_scale,
            skill_windup: 32,
            skill_cast: 53,
        }))
    }
}
