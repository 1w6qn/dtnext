use super::schema::{facing, fields, health, id, infection, nullable, position, token, uint};
use anyhow::{Context, Result, ensure};
use serde_json::Value;

pub(super) fn check(row: &Value) -> Result<()> {
    for (index, event) in row["events"]
        .as_array()
        .context("缺少 events")?
        .iter()
        .enumerate()
    {
        validate(event).with_context(|| format!("events[{index}]"))?;
    }
    Ok(())
}

fn amount(value: &Value) -> bool {
    value.as_f64().is_some_and(|n| n.is_finite() && n >= 0.)
}

fn health_change(event: &Value) -> Result<()> {
    fields(event, &["amount"], amount)?;
    fields(event, &["hp"], health)
}

fn validate(v: &Value) -> Result<()> {
    ensure!(super::text(&v["kind"]), "缺少有效的 kind");
    let kind = v["kind"].as_str().unwrap();
    let actor = match kind {
        "spawn"
        | "tree_cleared"
        | "shell_change"
        | "shell_cancel"
        | "shell_drop"
        | "enemy_expired"
        | "summon_decay"
        | "fractal_end"
        | "air_request"
        | "air_cancel"
        | "air_repeat"
        | "air_arrival"
        | "born"
        | "kill"
        | "civilian_death"
        | "unharmful_exit"
        | "leak"
        | "fall"
        | "reviving"
        | "revive"
        | "waypoint"
        | "reveal"
        | "invisible"
        | "stun"
        | "stun_immune"
        | "stun_end"
        | "seal"
        | "death_blast"
        | "enemy_boom_queued"
        | "enemy_boom"
        | "bomb_run"
        | "bomb_dash"
        | "enemy_blast"
        | "attack_modifier"
        | "attack_modifier_end" => "e",
        "deploy"
        | "store_energy"
        | "release_energy"
        | "chain_jump"
        | "gain_sp"
        | "preplaced"
        | "periodic_dp"
        | "charge"
        | "withdraw"
        | "death"
        | "attack_dp"
        | "self_heal"
        | "skill"
        | "skill_end"
        | "skill_self_heal"
        | "ammo"
        | "heal"
        | "arts_heal"
        | "dodge"
        | "unblock"
        | "block"
        | "push_on_deploy"
        | "deployment_loss"
        | "periodic_damage"
        | "air_weaken"
        | "erosion"
        | "erosion_burst"
        | "armor_loss"
        | "frost_aura"
        | "attack_speed_modifier"
        | "attack_speed_modifier_end"
        | "buff"
        | "buff_end"
        | "income"
        | "upkeep"
        | "deploy_heal"
        | "arts_fragile"
        | "deploy_blast"
        | "forced_withdraw"
        | "summon_skipped" => "a",
        "summon" | "summon_end" | "summon_hit" | "shadow_skill" => "t",
        "device" => "d",
        "roadblock_stop" | "roadblock_release" | "roadblock_destroyed" => "b",
        "windup" | "release" | "projectile" | "attack_interrupted" | "miss" => "ae",
        "hit" | "infection" | "infection_damage" | "vent_damage" | "regeneration" => "aetd",
        _ => "",
    };
    if !actor.is_empty() {
        ensure!(id(&v["unit"], actor), "{kind} 实例标识 unit 缺失或无效");
    }
    match kind {
        "roadblock_stop" | "roadblock_release" => fields(v, &["target"], |n| id(n, "e"))?,
        "roadblock_destroyed" => fields(v, &["position"], position)?,
        "card_unlocked" | "battle_event" => fields(v, &["key"], token)?,
        "victory_countdown" | "air_repeat" => fields(v, &["due"], uint)?,
        "hangar" => {
            fields(v, &["position"], position)?;
            fields(v, &["active"], Value::is_boolean)?;
        }
        "air_request" => {
            fields(v, &["key"], token)?;
            fields(v, &["due", "cell"], uint)?;
        }
        "air_weaken" => {
            fields(v, &["source"], |n| id(n, "e"))?;
            fields(v, &["factor"], Value::is_number)?;
            fields(v, &["until"], uint)?;
        }
        "air_cancel" => fields(v, &["key"], token)?,
        "air_arrival" | "tree_cleared" | "shell_drop" => fields(v, &["position"], position)?,
        "shell_change" => fields(v, &["until"], uint)?,
        "fractal_end" => fields(v, &["parent"], |n| id(n, "e"))?,
        "summon_decay" | "erosion_burst" => health_change(v)?,
        "erosion" => {
            fields(v, &["source"], |n| id(n, "e"))?;
            fields(v, &["value"], amount)?;
        }
        "spawn" => {
            fields(v, &["key"], token)?;
            fields(v, &["wave", "track"], uint)?;
            if v.get("device").is_some() {
                fields(v, &["device"], token)?;
                fields(v, &["position"], position)?;
                fields(v, &["required"], Value::is_boolean)?;
            }
            if v.get("parent").is_some() {
                fields(v, &["parent"], |n| id(n, "e"))?;
                fields(v, &["position"], position)?;
                fields(v, &["required"], Value::is_boolean)?;
            }
        }
        "windup" | "release" => {
            fields(v, &["targets"], super::schema::targets)?;
            if kind == "windup" {
                fields(v, &["release"], uint)?;
            }
        }
        "projectile" | "miss" => {
            fields(v, &["target"], |n| id(n, "aeb"))?;
            if kind == "projectile" {
                fields(v, &["speed"], Value::is_number)?;
            } else {
                fields(v, &["reason"], token)?;
            }
        }
        "chain_jump" => {
            fields(v, &["from", "target"], |n| id(n, "aeb"))?;
            fields(v, &["hop", "power"], uint)?;
        }
        "attack_interrupted" => fields(v, &["reason"], token)?,
        "periodic_dp" => fields(v, &["amount", "dp"], uint)?,
        "charge" => fields(v, &["charges"], uint)?,
        "store_energy" | "release_energy" => fields(v, &["amount"], uint)?,
        "gain_sp" => {
            fields(v, &["sp"], uint)?;
            fields(v, &["source"], token)?;
        }
        "bard" => {
            fields(v, &["target"], |n| id(n, "a"))?;
            super::schema::song(&v["song"])?;
            fields(v, &["block", "max_hp"], uint)?;
            fields(v, &["hp"], health)?;
        }
        "deploy" | "preplaced" | "device" => {
            fields(v, &["key"], token)?;
            fields(v, &["cost"], Value::is_i64)?;
            if kind != "device" {
                fields(v, &["position"], position)?;
                fields(v, &["facing"], facing)?;
            }
        }
        "summon" => {
            fields(v, &["owner"], |n| id(n, "a"))?;
            fields(v, &["key"], token)?;
            fields(v, &["position"], position)?;
            fields(v, &["skill_ready", "sp"], uint)?;
            fields(v, &["owner_camouflage"], Value::is_boolean)?;
        }
        "summon_end" | "summon_skipped" => fields(v, &["reason"], token)?,
        "income" | "passive_dp" | "attack_dp" => fields(v, &["amount"], Value::is_i64)?,
        "upkeep" => fields(v, &["amount", "dp"], Value::is_i64)?,
        "deploy_heal" => {
            fields(v, &["target"], |n| id(n, "a"))?;
            health_change(v)?;
        }
        "arts_fragile" | "deploy_blast" => {
            fields(v, &["target"], |n| id(n, "e"))?;
            fields(v, &["until"], uint)?;
            fields(v, &["scale"], Value::is_number)?;
            if kind == "deploy_blast" {
                health_change(v)?;
            }
        }
        "forced_withdraw" => fields(v, &["cost", "dp"], Value::is_i64)?,
        "withdraw" => fields(v, &["refund"], Value::is_i64)?,
        "civilian_death" | "leak" => fields(v, &["life"], Value::is_i64)?,
        "unblock" | "block" | "push_on_deploy" => fields(v, &["target"], |n| id(n, "e"))?,
        "buff" | "buff_end" | "enemy_blast" => {
            fields(v, &["target"], |n| id(n, "a"))?;
            if kind == "buff" {
                fields(v, &["max_hp"], uint)?;
                fields(v, &["hp"], health)?;
                fields(v, &["attack_bonus"], Value::is_number)?;
            }
        }
        "hit" | "heal" | "arts_heal" | "shadow_skill" => {
            fields(v, &["target"], |n| id(n, "aetb"))?;
            health_change(v)?;
            if kind == "hit" {
                fields(v, &["effect"], token)?;
                if id(&v["unit"], "a") {
                    fields(v, &["hits"], uint)?;
                    fields(v, &["strike"], Value::is_boolean)?;
                }
            }
            if kind == "shadow_skill" {
                fields(v, &["slow_until", "skill_ready"], uint)?;
            }
        }
        "dodge" => {
            fields(v, &["source"], |n| id(n, "e"))?;
            fields(v, &["effect"], token)?;
        }
        "summon_hit" | "self_heal" | "periodic_damage" | "deployment_loss" | "infection_damage"
        | "vent_damage" | "skill_self_heal" | "aftershock" | "extra_arts" | "execute"
        | "execute_transfer" | "necrosis_tick" | "element_damage" | "healing_over_time" => {
            health_change(v)?;
            if kind == "execute" {
                fields(v, &["previous_hp"], health)?;
            }
            if kind == "summon_hit" {
                fields(v, &["source"], token)?;
            }
            if kind == "skill_self_heal" {
                fields(v, &["next"], uint)?;
            }
        }
        "skill" if v.get("enabled").is_some() => {
            fields(v, &["enabled"], Value::is_boolean)?;
            fields(v, &["block", "next"], uint)?;
        }
        "skill" => {
            fields(v, &["automatic"], Value::is_boolean)?;
            nullable(v, &["until", "next", "ammo"], uint)?;
            fields(v, &["dp"], Value::is_i64)?;
        }
        "skill_end" => {
            fields(v, &["reason"], token)?;
            fields(v, &["next"], uint)?;
        }
        "ammo" => fields(v, &["left"], uint)?,
        "regeneration" => fields(v, &["delta"], Value::is_number)?,
        "danger_level" => fields(v, &["level", "limit", "wave"], uint)?,
        "death_blast" => {
            fields(v, &["power"], uint)?;
            fields(v, &["radius"], Value::is_number)?;
        }
        "enemy_boom_queued" => fields(v, &["due"], uint)?,
        "enemy_boom" => {
            fields(v, &["radius"], Value::is_number)?;
            fields(v, &["position"], |n| {
                n.as_array()
                    .is_some_and(|a| a.len() == 2 && a.iter().all(Value::is_number))
            })?;
        }
        "bomb_run" => fields(v, &["release", "accelerate_at"], uint)?,
        "bomb_dash" => fields(v, &["speed_scale"], Value::is_number)?,
        "armor_loss" => {
            fields(v, &["source"], |n| id(n, "e"))?;
            fields(v, &["shred"], super::schema::shred)?;
            fields(v, &["per_stack"], Value::is_i64)?;
            fields(v, &["stacks"], uint)?;
        }
        "frost_aura" => fields(v, &["ratio"], Value::is_number)?,
        "attack_modifier" | "attack_speed_modifier" => {
            fields(v, &["until"], uint)?;
            fields(
                v,
                &[if kind == "attack_modifier" {
                    "delta"
                } else {
                    "speed"
                }],
                Value::is_number,
            )?;
        }
        "stun" | "reviving" => fields(v, &["until"], uint)?,
        "revive" | "last_stand" | "health_aura" => fields(v, &["hp"], health)?,
        "necrosis" => fields(v, &["amount"], amount)?,
        "waypoint" => fields(v, &["node"], uint)?,
        "infection" => infection(&v["effect"]).context("effect")?,
        "seal" | "vent" => {
            fields(v, &["position"], position)?;
            if kind == "vent" {
                fields(v, &["amount"], amount)?;
            }
        }
        // 新事件仍参与逐字段比对，避免把尚未登记的扩展当作日志损坏。
        _ => {}
    }
    Ok(())
}
