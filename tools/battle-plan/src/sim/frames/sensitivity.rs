use super::*;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Omit {
    Hitboxes,
    EnemyEntry,
    AllyEntry,
    AllyWindup,
    EnemyWindup,
    Arc,
    AllyProjectile,
    EnemyProjectile,
}

impl Omit {
    fn remove(self, stage: &mut Stage) -> bool {
        let mut removed = false;
        for unit in &mut stage.enemies {
            let Some(m) = &mut unit.motion else { continue };
            match self {
                Self::Hitboxes => removed |= m.hitbox.take().is_some(),
                Self::EnemyEntry => removed |= m.start.take().is_some(),
                _ => {}
            }
            for action in [&mut m.melee, &mut m.ranged].into_iter().flatten() {
                match self {
                    Self::EnemyWindup => {
                        removed |= action.attack > 0.;
                        action.attack = 0.;
                    }
                    Self::Arc => removed |= action.projectile_arc.take().is_some(),
                    Self::EnemyProjectile => {
                        removed |= action.projectile_speed.take().is_some();
                        action.projectile_arc = None;
                    }
                    _ => {}
                }
            }
        }
        for m in &mut stage.timings {
            match self {
                Self::AllyEntry => {
                    removed |= m.start.take().is_some();
                    removed |= m.skill_start.take().is_some();
                }
                Self::AllyWindup => {
                    m.playback = None;
                    m.skill_playback = None;
                    removed |= m.attack.take().is_some();
                    removed |= m.skill_attack.take().is_some();
                }
                Self::Arc => {
                    removed |= m.projectile_arc.take().is_some();
                    removed |= m.skill_projectile_arc.take().is_some();
                }
                Self::AllyProjectile => {
                    removed |= m.projectile_speed.take().is_some();
                    removed |= m.skill_projectile_speed.take().is_some();
                    m.projectile_arc = None;
                    m.skill_projectile_arc = None;
                }
                _ => {}
            }
        }
        removed
    }
}

pub fn sensitivity(c: &Catalog, input: &Input, b: &Budget) -> Result<Value> {
    let source = input.load(c, b)?;
    let base = Battle::new(&source, &input.orders, false)?.finish(b)?;
    let mut cases = Vec::new();
    for omit in [
        Omit::Hitboxes,
        Omit::EnemyEntry,
        Omit::AllyEntry,
        Omit::AllyWindup,
        Omit::EnemyWindup,
        Omit::Arc,
        Omit::AllyProjectile,
        Omit::EnemyProjectile,
    ] {
        let mut modified = input.load(c, b)?;
        if !omit.remove(&mut modified) {
            cases.push(json!({"omitted":omit,"status":"not_applicable"}));
            continue;
        }
        let mut reference = Battle::new(&source, &input.orders, true)?;
        let mut trial = Battle::new(&modified, &input.orders, true)?;
        let experiment = (|| -> Result<Value> {
            let (first, combat) = timing::divergence(&mut reference, &mut trial, b)?;
            let outcome = trial.finish(b)?.outcome;
            Ok(
                json!({"omitted":omit,"status":"trial","first_difference":first,
                "first_combat_effect":combat,"outcome":outcome,
                "tick_delta":i64::from(outcome.tick)-i64::from(base.outcome.tick)}),
            )
        })();
        match experiment {
            Ok(row) => cases.push(row),
            Err(err) if b.should_stop() => return Err(err),
            Err(err) => {
                cases.push(json!({"omitted":omit,"status":"invalid","reason":format!("{err:#}")}))
            }
        }
        ensure!(
            reference.finish(b)?.outcome == base.outcome,
            "sensitivity_baseline_diverged"
        );
    }
    Ok(
        json!({"format":"dtnext-sensitivity-v1","source":base,"client_verified":false,
        "cases":cases,"scope":"每个变体仅在独立副本中撤去一类资源输入。差异以完整本地模型为参照，不能据此判断哪种结果符合客户端。变体不发布为方案或验收记录。"}),
    )
}
