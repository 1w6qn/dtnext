use super::*;
use crate::roster::timing::{Playback, Reset, enemy::Attack};

#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Medic {
    Mephi { radius: f32, regen_bonus: f32 },
    Singer(Singer),
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Singer {
    pub initial: u32,
    pub cooldown: u32,
    pub heal_scale: f32,
    pub shield_recover: u32,
    pub shield_invincible: u32,
    pub shield_duration: u32,
    pub shield_heal: i32,
    pub shield_defense: i32,
    pub shield_res: i32,
    pub rage_recover: u32,
    pub rage_min_hp: f32,
    pub rage_bonus: f32,
}

impl Singer {
    fn read(f: &Definition<'_>) -> Option<Self> {
        let heal = f.cast("Heal", ["atk_scale"])?;
        let whole = |key| {
            let n = f.talent(key)?;
            (n.fract() == 0. && n >= 0. && n < i32::MAX as f32).then_some(n as i32)
        };
        let duration = |key| frames(f.talent(key)?).ok().filter(|&t| t > 0);
        let recover = |key| {
            frames(f.cast(key, ["duration"])?.values[0])
                .ok()
                .filter(|&t| t > 0)
        };
        let p = Self {
            initial: heal.initial,
            cooldown: heal.cooldown,
            heal_scale: heal.values[0],
            shield_recover: recover("smephi_state_2[recover]")?,
            shield_invincible: duration("reborn.smephi_t_state_2[reborn_invincible].duration")?,
            shield_duration: duration("reborn.smephi_suicide_after_buff.duration")?,
            shield_heal: whole("reborn.smephi_heal[sheild].value")?,
            shield_defense: whole("shield.def")?,
            shield_res: whole("shield.magic_resistance")?,
            rage_recover: recover("smephi_state_3[recover]")?,
            rage_min_hp: f.talent("reborn.min_hp_ratio")?,
            rage_bonus: f.talent("reborn.smephi_t_state_3[reborn].atk")?,
        };
        (p.heal_scale > 0.
            && p.rage_min_hp > 0.
            && p.rage_min_hp <= 1.
            && p.rage_bonus >= 0.
            && p.shield_recover == duration("reborn.duration")?
            && p.rage_recover == p.shield_recover
            && f.talent("healaura.hp_recovery_per_sec")? == 0.)
            .then_some(p)
    }
}

impl Medic {
    pub(super) fn parse(
        pkg: &Package,
        id: &str,
        fields: &Definition<'_>,
        damage: Option<&str>,
    ) -> Result<Option<Self>> {
        if damage != Some("HEAL") {
            return Ok(None);
        }
        // 三批同版 enm_pfb_17/18、enm_art_16、projectiles 与 buff_template_holder 相同。
        ensure!(
            faction::verified_release(pkg)
                && fields.outer("PrefabKey").and_then(|v| v.str("MValue")) == Some(id)
                && fields.outer_integer("Motion", -1) == 0
                && fields.int("Atk", 0) > 0,
            "support_enemy"
        );
        let medic = match (id, fields.outer_integer("ApplyWay", -1)) {
            ("enemy_1507_mephi", 0) => Self::Mephi {
                radius: fields
                    .outer("RangeRadius")
                    .and_then(|v| v.f32("MValue"))
                    .filter(|&n| n.is_finite() && n > 0.)
                    .context("missing_enemy_heal_range")?,
                regen_bonus: fields
                    .talent("healaura.hp_recovery_per_sec")
                    .filter(|&n| n >= 0.)
                    .context("missing_enemy_regen_aura")?,
            },
            ("enemy_1514_smephi", 2) if fields.radius() > 0. => {
                Self::Singer(Singer::read(fields).context("unsupported_enemy_medic_phase")?)
            }
            _ => bail!("support_enemy"),
        };
        Ok(Some(medic))
    }

    pub(super) fn bind(self, book: Option<Record<'_>>, out: &mut abilities::Parsed) {
        out.special.medic = Some(self);
        let gaps = &mut out.gaps;
        gaps.remove("boss_phases_not_simulated");
        gaps.remove("ambiguous_enemy_damage");
        gaps.remove("talent_not_simulated:healaura.hp_recovery_per_sec");
        gaps.insert("enemy_heal_selection_and_cast_timing_unverified".into());
        if let Some(book) = book {
            for (index, entry) in book.record_positions("AbilityList") {
                let covered = match (self, entry.str("Text")) {
                    (
                        Self::Mephi { regen_bonus, .. },
                        Some("全场的敌方单位的自然生命回复速度加倍"),
                    ) => regen_bonus == 1.,
                    (Self::Mephi { .. }, Some("普通攻击能够同时治疗3名敌方单位")) => {
                        true
                    }
                    (
                        Self::Singer(_),
                        Some(
                            "活性状态"
                            | "休眠状态"
                            | "生命值首次降至0后一段时间内进入休眠状态"
                            | "防御力和法术抗性提升，且生命持续恢复",
                        ),
                    ) => true,
                    _ => false,
                };
                if covered {
                    gaps.remove(&format!("handbook_ability_not_simulated:{index}"));
                }
            }
        }
        match self {
            Self::Mephi { .. } => {
                gaps.insert("enemy_regen_aura_targets_and_stacking_unverified".into());
            }
            Self::Singer(_) => {
                out.unblockable = true;
                out.targets = 2;
                for key in ["Heal", "smephi_state_2[recover]", "smephi_state_3[recover]"] {
                    gaps.remove(&format!("skill_not_simulated:{key}"));
                }
                for key in [
                    "reborn.smephi_t_state_2[reborn_invincible].duration",
                    "shield.def",
                    "shield.magic_resistance",
                    "reborn.smephi_suicide_after_buff.duration",
                    "reborn.min_hp_ratio",
                    "reborn.smephi_t_state_3[reborn].atk",
                    "reborn.duration",
                    "reborn.smephi_heal[sheild].value",
                ] {
                    gaps.remove(&format!("talent_not_simulated:{key}"));
                }
                gaps.insert("enemy_medic_phase_wave_hooks_not_simulated".into());
                gaps.insert("enemy_medic_phase_timing_and_retained_effects_unverified".into());
                gaps.insert("enemy_medic_rage_invincibility_duration_unknown".into());
                gaps.insert("enemy_medic_heal_host_filter_unverified".into());
            }
        }
    }

    // enm_art_16 的原速 OnAttack 和动画全长。前摇由同一动作播放时钟换算。
    pub(crate) fn heal_motion(self) -> (f32, Playback) {
        match self {
            Self::Mephi { .. } => (33. / 30., playback(95.)),
            Self::Singer(_) => (28. / 30., playback(80.)),
        }
    }
}

fn playback(duration: f32) -> Playback {
    Playback {
        duration: duration / 30.,
        max_scale: Some(1.),
        reset: Reset::HalfFrame,
    }
}

impl Enemy {
    pub(crate) fn pure_medic(&self) -> bool {
        matches!(self.abilities.medic, Some(Medic::Mephi { .. }))
    }

    pub(crate) fn singer(&self) -> bool {
        matches!(self.abilities.medic, Some(Medic::Singer(_)))
    }

    pub(crate) fn singer_attack(&self) -> Option<Attack> {
        // Default/Rage 的 Body/Attack 均指向 projectile_enemy_smephi。
        self.singer().then_some(Attack {
            attack: 49. / 30.,
            playback: Some(playback(70.)),
            projectile_speed: Some(8.),
            projectile_required: true,
            projectile_arc: None,
        })
    }
}
