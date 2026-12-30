use super::{BTreeMap, BTreeSet, FPS, Modifier, Record, frames};
use anyhow::{Context, Result, ensure};
use serde::Serialize;

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct Environment {
    pub deployment_loss: Option<f32>,
    pub periodic: Option<Periodic>,
    pub death_blast: Option<DeathBlast>,
    pub danger: Option<Danger>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Periodic {
    pub every: u32,
    pub amount: i32,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct DeathBlast {
    pub radius: f32,
    pub scale: f32,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Danger {
    pub initial: u32,
    pub step_limits: Vec<u32>,
    // 保留原表单位。显式的 atk=0 或 def=0 与省略字段含义不同。
    pub per_level: BTreeMap<String, f32>,
    pub blacklist: Vec<String>,
}

#[derive(Default)]
pub(super) struct Inputs {
    pub(super) environment: Environment,
    seen: BTreeSet<String>,
}

impl Inputs {
    pub(super) fn rune(&mut self, m: &Modifier, warnings: &mut BTreeSet<String>) {
        let mut path = match &m.origin {
            Some(origin) => format!("condition:{origin}:rune:{}", m.key),
            None => format!("rune:{}", m.key),
        };
        let Some(key) = m.targets.get("key").filter(|k| !k.trim().is_empty()) else {
            warnings.insert(format!("{path}:missing_key"));
            return;
        };
        path.push(':');
        path.push_str(key);
        let all = m.tile == 3 && (m.profession == 1023 || m.origin.is_some());
        if !all {
            warnings.insert(format!("{path}:mask:{}:{}", m.profession, m.tile));
        }
        if m.key == "env_system_new"
            || !matches!(
                key.as_str(),
                "periodic_damage" | "deploy_damage" | "legion_aoe_damage_on_dead"
            )
        {
            if let Some(field) = &m.duplicate {
                warnings.insert(format!("{path}:duplicate_parameter:{field}"));
            }
            let fields = m
                .values
                .keys()
                .chain(m.targets.keys())
                .filter(|name| name.as_str() != "key")
                .map(String::as_str)
                .collect::<Vec<_>>();
            if fields.is_empty() {
                warnings.insert(format!("{path}:not_simulated"));
            } else {
                warnings.insert(format!("{path}:not_simulated:{}", fields.join(",")));
            }
            return;
        }
        self.apply(key, &path, m, all, warnings);
    }

    pub(super) fn global(
        &mut self,
        key: &str,
        row: Record<'_>,
        warnings: &mut BTreeSet<String>,
    ) -> Result<()> {
        let path = format!("global:{key}");
        if !matches!(key, "periodic_damage" | "legion_mode_enemy_boost") {
            warnings.insert(path);
            return Ok(());
        }
        let all = row.bool("PassProfessionMaskFlag") == Some(false)
            && row.i64("ProfessionMask") == Some(0)
            && row.i64("PlayerSideMask") == Some(0);
        if !all {
            warnings.insert(format!("{path}:unsupported_target_mask"));
        }
        let m = Modifier::global(key, row)?;
        self.apply(key, &path, &m, all, warnings);
        Ok(())
    }

    fn apply(
        &mut self,
        key: &str,
        path: &str,
        m: &Modifier,
        mut valid: bool,
        warnings: &mut BTreeSet<String>,
    ) {
        // 任一来源重复声明即撤销前一个效果，叠加与覆盖次序未经确认。
        if !self.seen.insert(key.to_owned()) {
            warnings.insert(format!("{path}:duplicate_effect"));
            valid = false;
        }
        if let Some(field) = &m.duplicate {
            warnings.insert(format!("{path}:duplicate_parameter:{field}"));
            valid = false;
        }
        let (numbers, strings): (&[&str], &[&str]) = match key {
            "periodic_damage" => (&["interval", "damage"], &[]),
            "deploy_damage" => (&["hp_ratio"], &[]),
            "legion_aoe_damage_on_dead" => (&["range_radius", "atk_scale"], &[]),
            "legion_mode_enemy_boost" => {
                warnings.insert("legion_equipment_and_intermission_not_simulated".into());
                if m.values.contains_key("heal_scale") {
                    warnings.insert(format!("{path}:healing_received_scale_not_simulated"));
                }
                (
                    &[
                        "init_stack_cnt",
                        "max_hp",
                        "atk",
                        "def",
                        "move_speed",
                        "attack_speed",
                        "magic_resistance",
                        "hp_recovery_per_sec",
                        "hp_recovery_per_sec_by_max_hp_ratio",
                        "heal_scale",
                        "danger_grade",
                    ],
                    &["danger_level_step_limit", "legion_buff_blacklist"],
                )
            }
            _ => return,
        };
        for field in m
            .values
            .keys()
            .filter(|k| !numbers.contains(&k.as_str()))
            .chain(m.targets.keys().filter(|k| {
                !(k.as_str() == "key" && m.key == "env_gbuff_new") && !strings.contains(&k.as_str())
            }))
        {
            warnings.insert(format!("{path}:unsupported_parameter:{field}"));
            valid = false;
        }
        let env = &mut self.environment;
        match key {
            "periodic_damage" => {
                env.periodic = checked(periodic(m), valid, path, warnings);
            }
            "deploy_damage" => {
                env.deployment_loss = checked(deployment_loss(m), valid, path, warnings);
            }
            "legion_aoe_damage_on_dead" => {
                env.death_blast = checked(death_blast(m), valid, path, warnings);
            }
            "legion_mode_enemy_boost" => {
                env.danger = checked(danger(m), valid, path, warnings);
                if m.values.contains_key("danger_grade") {
                    warnings.insert(format!("{path}:unsupported_parameter:danger_grade"));
                }
                if env
                    .danger
                    .as_ref()
                    .is_some_and(|d| d.initial > d.step_limits[0])
                {
                    warnings.insert(format!("{path}:initial_above_first_step_limit"));
                }
            }
            _ => unreachable!(),
        }
    }
}

fn checked<T>(
    value: Result<T>,
    valid: bool,
    path: &str,
    warnings: &mut BTreeSet<String>,
) -> Option<T> {
    match value {
        Ok(value) => valid.then_some(value),
        Err(error) => {
            warnings.insert(format!("{path}:{error}"));
            None
        }
    }
}

fn periodic(m: &Modifier) -> Result<Periodic> {
    let interval = m.num("interval")?;
    let every = frames(interval)?;
    ensure!(
        every > 0 && (interval * FPS as f32).fract() == 0.,
        "invalid_interval"
    );
    let amount = m.integer("damage")?;
    ensure!(amount > 0, "invalid_damage");
    Ok(Periodic { every, amount })
}

fn deployment_loss(m: &Modifier) -> Result<f32> {
    let ratio = m.num("hp_ratio")?;
    ensure!(ratio > 0. && ratio <= 1., "invalid_hp_ratio");
    Ok(ratio)
}

fn death_blast(m: &Modifier) -> Result<DeathBlast> {
    let radius = m.num("range_radius")?;
    let scale = m.num("atk_scale")?;
    ensure!(radius > 0. && scale > 0., "invalid_death_blast");
    Ok(DeathBlast { radius, scale })
}

fn danger(m: &Modifier) -> Result<Danger> {
    let initial = m.integer("init_stack_cnt")?;
    ensure!((0..=50).contains(&initial), "invalid_init_stack_cnt");
    let step_limits = m
        .targets
        .get("danger_level_step_limit")
        .context("missing_danger_level_step_limit")?
        .split('|')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .context("invalid_danger_level_step_limit")?;
    ensure!(
        step_limits.is_sorted() && step_limits.iter().all(|n| (1..=50).contains(n)),
        "invalid_danger_level_step_limit"
    );
    let mut per_level = m.values.clone();
    per_level.remove("init_stack_cnt");
    per_level.remove("danger_grade");
    let blacklist = m
        .targets
        .get("legion_buff_blacklist")
        .into_iter()
        .flat_map(|list| list.split('|'))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    ensure!(
        blacklist.iter().all(|id| !id.trim().is_empty()),
        "invalid_legion_buff_blacklist"
    );
    Ok(Danger {
        initial: initial as u32,
        step_limits,
        per_level,
        blacklist,
    })
}
