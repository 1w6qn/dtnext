use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn token(v: &Value) -> bool {
    super::version(v)
        && v.as_str()
            .is_some_and(|s| !s.chars().any(|c| c.is_control() || c.is_whitespace()))
}

pub(super) fn id(v: &Value, prefixes: &str) -> bool {
    let Some((prefix, number)) = v.as_str().and_then(|s| s.split_once(':')) else {
        return false;
    };
    prefix.len() == 1
        && prefixes.contains(prefix)
        && (number.len() == 1 || !number.starts_with('0'))
        && number.bytes().all(|b| b.is_ascii_digit())
        && number.parse::<usize>().is_ok()
}

pub(super) fn uint(v: &Value) -> bool {
    v.as_u64().is_some_and(|n| u32::try_from(n).is_ok())
}

pub(super) fn health(v: &Value) -> bool {
    v.as_f64()
        .is_some_and(|n| (0.0..=f64::from(u32::MAX)).contains(&n))
}

fn pair(v: &Value, predicate: fn(&Value) -> bool) -> bool {
    v.as_array()
        .is_some_and(|a| a.len() == 2 && a.iter().all(predicate))
}

pub(super) fn position(v: &Value) -> bool {
    pair(v, |p| p.as_u64().is_some_and(|n| i16::try_from(n).is_ok()))
}

pub(super) fn facing(v: &Value) -> bool {
    matches!(v.as_str(), Some("up" | "right" | "down" | "left"))
}

pub(super) fn fields(row: &Value, keys: &[&str], valid: impl Fn(&Value) -> bool) -> Result<()> {
    for &key in keys {
        ensure!(row.get(key).is_some_and(&valid), "缺少 {key} 或类型无效");
    }
    Ok(())
}

pub(super) fn shred(value: &Value) -> bool {
    value.as_object().is_some_and(|obj| {
        obj.len() == 1
            && obj.iter().all(|(key, n)| {
                matches!(key.as_str(), "acid" | "rend") && n.as_i64().is_some_and(|v| v < 0)
            })
    })
}

pub(super) fn nullable(row: &Value, keys: &[&str], valid: fn(&Value) -> bool) -> Result<()> {
    for &key in keys {
        ensure!(
            row.get(key).is_some_and(|v| v.is_null() || valid(v)),
            "缺少 {key} 或类型无效，空值需显式记录 null"
        );
    }
    Ok(())
}

pub(super) fn infection(v: &Value) -> Result<()> {
    fields(v, &["attack", "speed"], Value::is_number)?;
    fields(v, &["cell", "until", "next"], uint)?;
    fields(v, &["damage"], Value::is_i64)
}

pub(super) fn song(v: &Value) -> Result<()> {
    fields(v, &["attack_ratio", "defense_ratio"], Value::is_number)?;
    fields(
        v,
        &["attack", "defense", "hp", "block", "recovery"],
        Value::is_i64,
    )
}

fn operator(v: &Value) -> Result<()> {
    fields(v, &["next_search"], uint)?;
    let status = &v["afflictions"];
    fields(
        status,
        &["immunity_until", "armor_loss", "weakened_until"],
        uint,
    )?;
    fields(status, &["erosion", "factor"], Value::is_number)?;
    song(&v["song"]).context("song")?;
    fields(
        &v["battle_bonus"],
        &["attack", "defense", "speed"],
        Value::is_number,
    )?;
    fields(v, &["taunt"], Value::is_i64)?;
    fields(v, &["liberation"], Value::is_number)?;
    nullable(v, &["storage"], Value::is_object)?;
    if v["storage"].is_object() {
        fields(&v["storage"], &["since", "stacks"], uint)?;
        nullable(&v["storage"], &["frozen", "idle_since"], uint)?;
        fields(&v["storage"], &["reset_once"], Value::is_boolean)?;
    }
    let windup = v.get("windup").context("缺少攻击前摇记录")?;
    if !windup.is_null() {
        fields(windup, &["began", "release", "power"], uint)?;
        fields(windup, &["effect"], token)?;
        fields(windup, &["targets"], targets)?;
        nullable(windup, &["speed"], Value::is_number)?;
        check_arc(windup, false)?;
    }
    fields(&v["chill"], &["cold_until", "frozen_until"], uint)?;
    fields(v, &["position"], position)?;
    fields(v, &["facing"], facing)?;
    fields(
        v,
        &[
            "deployed",
            "next_attack",
            "block",
            "block_used",
            "skill_until",
            "drone_stacks",
            "strike_progress",
            "max_hp",
        ],
        uint,
    )?;
    fields(
        v,
        &["toggle", "camouflaged", "status_resist", "preplaced"],
        Value::is_boolean,
    )?;
    fields(v, &["training"], |v| pair(v, Value::is_number))?;
    for h in v["healing"].as_array().context("缺少持续治疗记录")? {
        fields(h, &["source", "power", "stacks", "next", "until"], uint)?;
        fields(h, &["scale"], Value::is_number)?;
    }
    fields(v, &["attack_bonus", "frost_speed_ratio"], Value::is_number)?;
    fields(v, &["defense"], uint)?;
    for key in ["acid", "rend"] {
        let stack = &v["armor_loss"][key];
        fields(stack, &["count"], uint)?;
        fields(stack, &["first"], Value::is_i64)?;
    }
    nullable(
        v,
        &[
            "next_income",
            "next_upkeep",
            "sp_frames",
            "skill_ready",
            "ammo",
            "last_stand_until",
        ],
        uint,
    )?;
    nullable(v, &["drone_target"], |id_value| id(id_value, "e"))?;
    fields(v, &["buff_targets"], |n| {
        n.as_array().is_some_and(|a| a.iter().all(|v| id(v, "a")))
    })?;
    fields(v, &["attack_speed_modifiers"], |n| {
        n.as_array().is_some_and(|a| {
            a.iter().all(|entry| {
                entry
                    .as_array()
                    .is_some_and(|pair| pair.len() == 2 && uint(&pair[0]) && pair[1].is_number())
            })
        })
    })
}

fn enemy(v: &Value) -> Result<()> {
    fields(v, &["airborne"], Value::is_boolean)?;
    fields(v, &["next_search"], uint)?;
    fields(v, &["velocity"], |p| pair(p, Value::is_number))?;
    fields(&v["escort"], &["defense"], uint)?;
    fields(&v["escort"], &["regen"], Value::is_number)?;
    let state = v.get("support").context("缺少敌方召唤状态 support")?;
    if !state.is_null() {
        nullable(state, &["parent", "root", "expires", "decay"], uint)?;
        fields(state, &["attacks", "hits", "pending"], uint)?;
        fields(
            state,
            &["airborne", "stationary", "attack_called", "defense_called"],
            Value::is_boolean,
        )?;
        nullable(state, &["destination"], |d| {
            d["row"].is_number() && d["col"].is_number()
        })?;
    }
    let stats = &v["stats"];
    fields(stats, &["max_hp", "attack", "interval"], uint)?;
    fields(stats, &["defense", "res", "regen_raw"], Value::is_i64)?;
    fields(stats, &["speed", "attack_speed"], Value::is_number)?;
    fields(v, &["civilian"], Value::is_boolean)?;
    nullable(v, &["stopped_by"], |n| id(n, "b"))?;
    let attack = v.get("windup").context("缺少敌方普攻前摇记录")?;
    if !attack.is_null() {
        fields(attack, &["began", "release"], uint)?;
        fields(attack, &["melee"], Value::is_boolean)?;
        fields(attack, &["targets"], targets)?;
        nullable(attack, &["speed"], Value::is_number)?;
        nullable(attack, &["repeat"], uint)?;
        check_arc(attack, false)?;
    }
    nullable(v, &["position"], position)?;
    nullable(v, &["coordinates"], |n| pair(n, Value::is_number))?;
    nullable(v, &["position_milli"], |n| pair(n, Value::is_i64))?;
    ensure!(
        v["coordinates"].is_null() == v["position_milli"].is_null(),
        "coordinates 与 position_milli 缺失状态不一致"
    );
    fields(
        v,
        &[
            "track",
            "node",
            "wave",
            "next_move",
            "next_attack",
            "weakened_until",
            "stunned_until",
            "slow_until",
        ],
        uint,
    )?;
    fields(
        v,
        &["targetable", "required", "unharmful", "gate"],
        Value::is_boolean,
    )?;
    nullable(v, &["arts_debuff"], Value::is_object)?;
    for status in v["weaknesses"].as_array().context("缺少限时脆弱记录")? {
        fields(status, &["source", "until"], uint)?;
        fields(status, &["scale"], Value::is_number)?;
        fields(status, &["arts"], Value::is_boolean)?;
    }
    fields(&v["necrosis"], &["loss", "weakness"], Value::is_number)?;
    fields(&v["necrosis"], &["start", "until", "next"], uint)?;
    if !v["arts_debuff"].is_null() {
        fields(&v["arts_debuff"], &["res", "addition"], Value::is_i64)?;
        fields(&v["arts_debuff"], &["until"], uint)?;
    }
    fields(v, &["attack_delta"], Value::is_number)?;
    nullable(v, &["blocked_at", "pending_born"], uint)?;
    nullable(v, &["blocked_by", "marked_by", "executed_by"], |n| {
        id(n, "a")
    })?;
    ensure!(
        v["blocked_by"].is_null() == v["blocked_at"].is_null(),
        "blocked_by 与 blocked_at 缺失状态不一致"
    );
    let state = &v["abilities"];
    fields(state, &["revived"], Value::is_boolean).context("abilities")?;
    fields(
        state,
        &[
            "next_blast",
            "next_seal",
            "visible_until",
            "bomb_ready",
            "accelerate_at",
        ],
        uint,
    )
    .context("abilities")?;
    nullable(state, &["revive_until"], uint).context("abilities")
}

fn summon(v: &Value) -> Result<()> {
    fields(&v["chill"], &["cold_until", "frozen_until"], uint)?;
    fields(v, &["position"], position)?;
    fields(v, &["owner"], |n| id(n, "a"))?;
    fields(v, &["skill"], token)?;
    fields(v, &["deployed", "skill_ready"], uint)?;
    ensure!(v["camouflaged"] == true, "缺少召唤物 camouflaged=true");
    Ok(())
}

fn unit(v: &Value) -> Result<()> {
    let prefix = match v["kind"].as_str() {
        Some("operator") => "a",
        Some("enemy") => "e",
        Some("summon") => "t",
        _ => bail!("缺少或无法识别的单位 kind"),
    };
    ensure!(id(&v["id"], prefix), "实例 id 必须为 {prefix}:序号");
    fields(v, &["key"], token)?;
    fields(v, &["hp"], health)?;
    let raw = v["hp_raw"].as_i64().context("缺少定点生命 hp_raw")?;
    ensure!(
        raw >= 0 && v["hp"].as_f64() == Some(raw as f64 / (1u64 << 32) as f64),
        "hp 与 hp_raw 不符"
    );
    fields(&v["recovery"], &["period_raw", "remaining_raw"], uint)?;
    let value = v.get("infection").context("缺少 infection")?;
    if !value.is_null() {
        infection(value).context("infection")?;
    }
    match prefix {
        "a" => operator(v),
        "e" => enemy(v),
        _ => summon(v),
    }
}

pub(super) fn targets(v: &Value) -> bool {
    v.as_array()
        .is_some_and(|rows| !rows.is_empty() && rows.iter().all(|row| id(row, "aeb")))
}

fn check_arc(row: &Value, flying: bool) -> Result<()> {
    let arc = row.get("arc").context("缺少弹道类型记录")?;
    if arc.is_null() {
        return Ok(());
    }
    ensure!(
        row["speed"].as_f64().is_some_and(|v| v > 0.),
        "抛物弹缺少速度"
    );
    if flying {
        fields(arc, &["height", "elevation"], Value::is_number)?;
        fields(arc, &["origin"], |p| pair(p, Value::is_number))?;
        fields(arc, &["duration", "elapsed"], uint)?;
        ensure!(
            arc["elapsed"].as_u64() < arc["duration"].as_u64(),
            "弹体已到期"
        );
    } else {
        fields(
            arc,
            &["raise_height", "no_raise_height_threshold"],
            Value::is_number,
        )?;
    }
    Ok(())
}

fn terrain(row: &Value) -> Result<()> {
    let danger = row.get("danger").context("缺少危险等级时钟")?;
    if !danger.is_null() {
        fields(danger, &["level", "elapsed", "limit"], uint)?;
        fields(danger, &["paused"], Value::is_boolean)?;
    }
    let mut unique = BTreeSet::new();
    for wall in row["barriers"].as_array().context("缺少路障记录")? {
        fields(wall, &["id"], |v| id(v, "b"))?;
        ensure!(unique.insert(wall["id"].as_str().unwrap()), "重复路障");
        fields(wall, &["key"], token)?;
        fields(wall, &["position"], position)?;
        fields(wall, &["hp"], health)?;
    }
    for shot in row["hostile_shots"]
        .as_array()
        .context("缺少敌方弹体记录")?
    {
        fields(shot, &["unit"], |n| id(n, "e"))?;
        fields(shot, &["target"], |n| id(n, "ae"))?;
        fields(
            shot,
            &["power", "released", "splash", "fall_remaining"],
            uint,
        )?;
        nullable(shot, &["shred"], shred)?;
        fields(shot, &["effect"], token)?;
        fields(shot, &["position"], |p| pair(p, Value::is_number))?;
        fields(shot, &["speed"], Value::is_number)?;
        check_arc(shot, true)?;
    }
    for shot in row["projectiles"].as_array().context("缺少弹体记录")? {
        fields(shot, &["unit"], |n| id(n, "a"))?;
        fields(shot, &["target"], |n| id(n, "aeb"))?;
        fields(shot, &["power", "released", "initial_power"], uint)?;
        fields(shot, &["visited"], |x| {
            x.as_array().is_some_and(|a| a.iter().all(|v| id(v, "aeb")))
        })?;
        fields(shot, &["effect"], token)?;
        fields(shot, &["position"], |p| pair(p, Value::is_number))?;
        fields(shot, &["speed"], Value::is_number)?;
        check_arc(shot, true)?;
    }
    for blast in row["explosions"].as_array().context("缺少延时爆炸队列")? {
        fields(blast, &["due", "source", "power", "cold"], uint)?;
        fields(blast, &["position"], |p| pair(p, Value::is_number))?;
        fields(blast, &["radius"], Value::is_number)?;
    }
    let mut cells = BTreeSet::new();
    for (i, tile) in row["sealed_tiles"]
        .as_array()
        .context("缺少 sealed_tiles")?
        .iter()
        .enumerate()
    {
        ensure!(
            position(tile) && cells.insert((tile[0].as_u64(), tile[1].as_u64())),
            "sealed_tiles[{i}] 格点无效或重复"
        );
    }
    let mut vents = BTreeSet::new();
    for (i, vent) in row["vents"]
        .as_array()
        .context("缺少 vents")?
        .iter()
        .enumerate()
    {
        ensure!(
            pair(vent, uint) && vents.insert(vent[0].as_u64()),
            "vents[{i}] 应为不重复的 [格点编号, 帧号]"
        );
    }
    let mut locked = BTreeSet::new();
    for key in row["locked_cards"]
        .as_array()
        .context("缺少 locked_cards")?
    {
        ensure!(
            token(key) && locked.insert(key.as_str()),
            "隐藏卡片标识缺失或重复"
        );
    }
    let mut keys = BTreeSet::new();
    for (i, r) in row["redeployment"]
        .as_array()
        .context("缺少 redeployment")?
        .iter()
        .enumerate()
    {
        ensure!(
            token(&r["key"]) && keys.insert(r["key"].as_str()) && uint(&r["removed"]),
            "redeployment[{i}] 标识重复、缺失或没有移除时间"
        );
        nullable(r, &["available"], uint).with_context(|| format!("redeployment[{i}]"))?;
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Instances(BTreeMap<String, String>);

impl Instances {
    fn bind(&mut self, v: &Value) -> Result<()> {
        let name = v["id"].as_str().context("缺少实例 id")?;
        let key = v["key"].as_str().context("缺少实例 key")?;
        if let Some(bound) = self.0.get(name) {
            ensure!(bound == key, "实例 {name} 在不同帧绑定了不同 key");
        } else {
            self.0.insert(name.to_owned(), key.to_owned());
        }
        Ok(())
    }

    pub fn check(&mut self, row: &Value) -> Result<()> {
        fields(row, &["wave", "slots"], uint)?;
        nullable(row, &["victory_due"], uint)?;
        let manager = &row["reinforcements"];
        fields(manager, &["created", "required"], uint)?;
        fields(manager, &["hangars"], |v| {
            v.as_array().is_some_and(|a| a.iter().all(uint))
        })?;
        for request in manager["requests"].as_array().context("缺少空援队列")? {
            fields(request, &["due", "to"], uint)?;
            fields(request, &["key"], token)?;
            fields(
                &request["parent"],
                &["ordinal", "enemy", "track", "wave"],
                uint,
            )?;
        }
        terrain(row)?;
        let mut active = BTreeSet::new();
        for (i, v) in row["devices"]
            .as_array()
            .context("缺少 devices")?
            .iter()
            .enumerate()
        {
            ensure!(
                id(&v["id"], "d")
                    && active.insert(v["id"].as_str().unwrap())
                    && token(&v["key"])
                    && position(&v["position"])
                    && uint(&v["ready"])
                    && v["used"].is_boolean(),
                "devices[{i}] 实例重复或状态不完整"
            );
            self.bind(v)?;
        }
        let units = row["units"].as_array().context("缺少 units")?;
        for (i, v) in units.iter().enumerate() {
            unit(v).with_context(|| format!("units[{i}] {}", v["id"]))?;
            ensure!(
                active.insert(v["id"].as_str().unwrap()),
                "units[{i}] 实例重复"
            );
            self.bind(v)?;
        }
        for (i, v) in units.iter().enumerate() {
            for key in ["owner", "blocked_by", "marked_by", "executed_by"] {
                if let Some(name) = v[key].as_str() {
                    ensure!(
                        active.contains(name),
                        "units[{i}].{key} 引用不在场的干员 {name}"
                    );
                }
            }
        }
        Ok(())
    }
}
