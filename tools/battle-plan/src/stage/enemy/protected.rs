use super::{Definition, Revive, abilities::Parsed, frames};
use anyhow::{Context, Result, ensure};
use dtnext_data::Package;

pub(super) const BELL: &str = "enemy_1576_spbell";
pub(super) const CART: &str = "enemy_10021_vtcar";
const CIVILIAN: &str = "enemy_1313_wdfmr";
const SCOUT: &str = "enemy_1313_wdfmr_2";

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct IdentityCheck {
    pub step: [u16; 2],
    pub threshold: u16,
    pub period: f32,
    pub max_cost: i32,
    pub elite: bool,
}

#[derive(Default)]
pub(super) struct Role {
    pub revive: Option<Revive>,
    pub identity_check: Option<IdentityCheck>,
    pub cannot_exit: bool,
}

impl Role {
    pub(super) fn bind(&self, abilities: &mut Parsed) {
        if let Some(check) = self.identity_check {
            abilities.special.identity_check = Some(check);
            abilities
                .gaps
                .remove("talent_not_simulated:civilianTalent.max_cost");
            abilities
                .gaps
                .insert("identity_check_tile_visibility_and_tick_order_unverified".into());
        }
        let Some(revive) = self.revive else {
            return;
        };
        abilities.special.revive = Some(revive);
        let (durations, gaps): (&[&str], &[&str]) = if self.cannot_exit {
            (
                &["reborn_1.duration", "reborn_2.duration"],
                &[
                    "spbell_prayer_interruption_and_route_rebuild_not_simulated",
                    "spbell_mode_switch_and_wave_release_not_simulated",
                    "spbell_revival_retained_effects_unverified",
                    "spbell_guard_break_and_boss_damage_not_simulated",
                ],
            )
        } else {
            (
                &["reborn.duration"],
                &[
                    "vtcar_defeat_stun_and_equipment_drop_not_simulated",
                    "vtcar_revival_effect_order_unverified",
                ],
            )
        };
        for key in durations {
            abilities
                .gaps
                .remove(&format!("talent_not_simulated:{key}"));
        }
        abilities.gaps.extend(gaps.iter().map(|g| (*g).to_owned()));
    }
}

pub(super) fn classify(pkg: &Package, id: &str, fields: &Definition<'_>) -> Result<Role> {
    if !matches!(id, BELL | CART | CIVILIAN | SCOUT) {
        return Ok(Role::default());
    }
    ensure!(
        pkg.release
            .as_ref()
            .is_some_and(
                |release| release.client_version.as_deref() == Some("2.8.01")
                    && release.res_version.as_deref() == Some("26-12-23-16-38-06-15908684")
            )
            && fields.outer("PrefabKey").and_then(|p| p.str("MValue")) == Some(id)
            && fields.outer_integer("Motion", -1) == 0,
        "protected_target"
    );
    let description = fields
        .outer("Description")
        .and_then(|r| r.str("MValue"))
        .context("protected_target")?;
    let ignored = fields
        .outer("NotCountInTotal")
        .and_then(|p| p.bool("MValue"));
    let method = fields.outer_integer("ApplyWay", -1);
    let life = fields.outer_integer("LifePointReduce", -1);
    let speed = fields.float("MoveSpeed", -1.);
    let skills = fields
        .layers
        .iter()
        .flat_map(|r| r.records("Skills"))
        .map(|s| s.str("PrefabKey"));
    let talents = |allowed: &[&str]| {
        fields
            .layers
            .iter()
            .flat_map(|r| r.records("TalentBlackboard"))
            .all(|r| r.str("Key").is_some_and(|key| allowed.contains(&key)))
    };
    let mut result = Role::default();
    // enm_pfb_13 的两种 CivilianMode 均有 [5]，初始可被阻挡。只在
    // civilian_mainline12[detectComplete] 生效时获得 BLOCK_FREE 和离场费用上限效果。
    if matches!(id, CIVILIAN | SCOUT) {
        let max_cost = fields
            .talent("civilianTalent.max_cost")
            .context("protected_target")?;
        let elite = id == SCOUT;
        ensure!(
            description == "<@eb.key>友好单位</>，确认身份后，撤回保护目标会为我方回复费用上限"
                && ignored.is_none()
                && method == 0
                && life == 0
                && speed == 0.65
                && skills.count() == 0
                && talents(&["civilianTalent.max_cost"])
                && if elite {
                    max_cost == 5.
                } else {
                    max_cost == 2. || max_cost == 15.
                },
            "protected_target"
        );
        result.identity_check = Some(IdentityCheck {
            step: [2, 3],
            threshold: 300,
            period: 0.1,
            max_cost: max_cost as i32,
            elite,
        });
        return Ok(result);
    }

    // enm_pfb_0、28 的重生次数均为 -1，满血恢复且不等下一波。
    ensure!(ignored == Some(true), "protected_target");
    let duration = if id == BELL {
        let time = fields
            .talent("reborn_1.duration")
            .context("protected_target")?;
        ensure!(
            description.starts_with("<@eb.key>友好单位</>")
                && method == 2
                && life == 1
                && speed == 0.8
                && fields.talent("reborn_2.duration") == Some(time)
                && skills.eq([Some("pray"), Some("hurt"), Some("big_attack")])
                && talents(&["reborn_1.duration", "reborn_2.duration", "passive.stun"]),
            "protected_target"
        );
        result.cannot_exit = true;
        time
    } else {
        ensure!(
            description.starts_with("不可阻挡，会被敌人攻击")
                && method == 0
                && life == 0
                && speed == 0.45
                && fields.int("Atk", -1) == 0
                && skills.count() == 0
                && talents(&["reborn.duration", "stunAttack.stun", "stunAttack.range_id"])
                && fields.talent("stunAttack.stun") == Some(5.)
                && fields
                    .entry("TalentBlackboard", "Key", "stunAttack.range_id")
                    .and_then(|row| row.str("ValueStr"))
                    == Some("x-5"),
            "protected_target"
        );
        fields
            .talent("reborn.duration")
            .context("protected_target")?
    };
    let duration = frames(duration)?;
    ensure!(duration > 0, "protected_target");
    result.revive = Some(Revive {
        duration,
        attack: 0.,
    });
    Ok(result)
}
