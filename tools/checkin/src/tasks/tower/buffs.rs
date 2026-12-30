use super::{
    squad::{role, ROLES},
    strategy::Opening,
    *,
};

mod active;

fn add(stats: &mut Value, key: &str, amount: f64) {
    // 模拟器按 (面板 + 加值) × 倍率计算，后置加值需折回面板。
    let factor = match key {
        "atkAdd" => "atkScale",
        "defAdd" => "defScale",
        "hpAdd" => "maxHpScale",
        "resAdd" => "resScale",
        "costAdd" => "costScale",
        _ => "",
    };
    let ratio = stats[factor].as_f64().unwrap_or(1.);
    if ratio > 0. && amount != 0. {
        stats[key] = json!(stats[key].as_f64().unwrap_or(0.) + amount / ratio);
    }
}

fn multiply(stats: &mut Value, key: &str, factor: f64) {
    stats[key] = json!(stats[key].as_f64().unwrap_or(1.) * factor.max(0.));
}

fn resistance(stats: &mut Value, value: f64) {
    if value > 0. {
        let previous = stats["damageReduction"].as_f64().unwrap_or(0.);
        stats["damageReduction"] = json!(1. - (1. - previous) * (1. - value.min(1.)));
    }
}

fn tactical(stats: &mut Value, id: &str) {
    match id {
        "tatical_pioneer_01" | "tatical_caster_01" => {
            multiply(stats, "atkScale", 1.2);
            add(stats, "spRecoveryAdd", 1. / 3.);
        }
        "tatical_warrior_01" | "tatical_caster_02" => multiply(stats, "atkScale", 1.4),
        "tatical_warrior_02" => {
            multiply(stats, "atkScale", 1.2);
            add(stats, "attackSpeedAdd", 20.);
        }
        "tatical_tank_01" => {
            multiply(stats, "defScale", 1.4);
            add(stats, "blockAdd", 1.);
        }
        "tatical_tank_02" => {
            multiply(stats, "defScale", 1.25);
            multiply(stats, "maxHpScale", 1.25);
        }
        "tatical_sniper_01" => add(stats, "attackSpeedAdd", 40.),
        "tatical_sniper_02" => {
            multiply(stats, "atkScale", 1.25);
            multiply(stats, "maxHpScale", 1.25);
        }
        "tatical_special_02" => {
            add(stats, "attackSpeedAdd", 20.);
            add(stats, "spRecoveryAdd", 1. / 3.);
        }
        _ => {}
    }
}

fn selected(mask: &Value, profession: &str) -> bool {
    if let Some(bits) = mask.as_u64() {
        let bit = match profession {
            "WARRIOR" => 1,
            "SNIPER" => 2,
            "TANK" => 4,
            "MEDIC" => 8,
            "SUPPORT" => 16,
            "CASTER" => 32,
            "SPECIAL" => 64,
            "PIONEER" => 512,
            _ => 0,
        };
        return bits == 0 || bits & bit != 0;
    }
    let key = text(mask);
    matches!(key, "" | "0")
        || key.eq_ignore_ascii_case("ALL")
        || key
            .split(|c: char| c.is_whitespace() || matches!(c, '|' | '/' | ','))
            .any(|part| role(part) == profession)
}

fn environment(name: &str, profession: &str) -> bool {
    if !name.starts_with("legion_sniper_char_damage_resistance")
        && [
            "enemy",
            "debuff",
            "gasbot",
            "supctl",
            "mercha",
            "cdkzmr",
            "trap",
            "cdheal",
            "cdcvrt",
            "cddiff",
            "cdaltar",
            "damage_sluggish",
            "damage_scale_base_on_distance",
            "atk_up_on_output_damage",
        ]
        .iter()
        .any(|hint| name.contains(*hint))
    {
        return false;
    }
    if name.starts_with("legion_sniper_") {
        return profession == "SNIPER";
    }
    if name.starts_with("legion_cdtank_") {
        return profession == "TANK";
    }
    if name.starts_with("legion_caster_") || name.starts_with("legion_cdcaster") {
        return profession == "CASTER";
    }
    true
}

fn rune(stats: &mut Value, member: &Value, row: &Value) {
    let profession = text(&member["profession"]);
    let selector = &row["selector"];
    let required = text(&selector["charIdFilter"]);
    let id = text(&member["charId"]);
    if !selected(&selector["professionMask"], profession)
        || (!required.is_empty() && required != id)
        || text(&selector["charIdExcludeFilter"]) == id
    {
        return;
    }
    let values = list(&row["blackboard"]);
    let property = |key: &str| {
        values
            .iter()
            .find(|entry| entry["key"] == key)
            .map_or("", |entry| text(&entry["valueStr"]))
    };
    match property("tag").to_ascii_lowercase().as_str() {
        "" => {}
        "abyssal" if member["groupId"] == "abyssal" => {}
        _ => return,
    }
    let kind = text(&row["key"]);
    let env = property("key").to_ascii_lowercase();
    if kind == "env_gbuff_new" && !environment(&env, profession) {
        return;
    }
    for entry in values {
        let Some(n) = entry["value"].as_f64() else {
            continue;
        };
        match (kind, text(&entry["key"])) {
            ("char_attribute_mul", "max_hp") => multiply(stats, "maxHpScale", n),
            ("char_attribute_mul", "atk") => multiply(stats, "atkScale", n),
            ("char_attribute_mul", "def") => multiply(stats, "defScale", n),
            ("char_attribute_mul", "res") => multiply(stats, "resScale", n),
            ("char_attribute_mul", "cost") => multiply(stats, "costScale", n),
            ("char_attribute_add", "max_hp") => add(stats, "hpAdd", n),
            ("char_attribute_add", "atk") => add(stats, "atkAdd", n),
            ("char_attribute_add", "def") => add(stats, "defAdd", n),
            ("char_attribute_add", "res") => add(stats, "resAdd", n),
            ("char_cost_add", "value") => add(stats, "costAdd", n),
            ("char_attribute_add" | "env_gbuff_new", "attack_speed") => {
                add(stats, "attackSpeedAdd", n)
            }
            ("char_attribute_add" | "env_gbuff_new", "block_cnt") => add(stats, "blockAdd", n),
            ("env_gbuff_new", "atk") => multiply(stats, "atkScale", 1. + n),
            ("env_gbuff_new", "def") => multiply(stats, "defScale", 1. + n),
            ("env_gbuff_new", "sp_recovery_per_sec") => add(stats, "spRecoveryAdd", n),
            ("env_gbuff_new", "sp") if env.starts_with("modify_sp[born]") => {
                add(stats, "initialSpBonus", n)
            }
            ("env_gbuff_new", "damage_scale") => multiply(stats, "damageScale", n),
            ("env_gbuff_new", "damage_resistance") => resistance(stats, n),
            ("env_gbuff_new", "respawn_time") => multiply(stats, "respawnScale", n),
            _ => {}
        }
    }
}

type Pieces = Vec<&'static str>;

fn handoff(tower: &Tower, id: &str, squad: &[Value], cap: usize) -> BTreeMap<String, Pieces> {
    let mut gear = BTreeMap::new();
    let mut history = BTreeMap::<String, Pieces>::new();
    if let Some((_, stage)) = tower.stage(id) {
        for step in list(&stage["strategies"]) {
            let tile = json!([step["location"], step["direction"]]).to_string();
            let parts = history.entry(tile).or_default();
            for (key, count) in entries(&step["tool_men"]) {
                let profession = role(key);
                if profession.is_empty() {
                    continue;
                }
                let available = cap.saturating_sub(parts.len());
                parts.extend(std::iter::repeat(profession).take(bounded(
                    count,
                    0,
                    0,
                    available as i64,
                )));
            }
            let core = text(&step["core"]);
            if let Some(op) = squad.iter().find(|row| row["name"] == core) {
                let profession = role(text(&op["profession"]));
                if !profession.is_empty() && parts.len() < cap {
                    parts.push(profession)
                }
                if !parts.is_empty() {
                    gear.insert(text(&op["charId"]).into(), parts.clone());
                }
            }
        }
    }
    gear
}

fn equipment(tower: &Tower, opening: &Opening, stats: &mut Value, parts: &[&str]) -> f64 {
    let mut reduction: f64 = 0.;
    for (index, profession) in ROLES.iter().enumerate() {
        let count = parts.iter().filter(|p| *p == profession).count();
        if count == 0 {
            continue;
        }
        let choices = list(&tower.data["legionModeBuffs"][*profession]["dataParts"]);
        let second = opening.equipment.get(index).is_some_and(|s| s == "B") && choices.len() > 1;
        let Some(choice) = choices.get(usize::from(second)) else {
            continue;
        };
        let phases = list(&choice["levelPhases"]);
        let Some(phase) = phases.get(count.min(phases.len()).saturating_sub(1)) else {
            continue;
        };
        let mut interval = 0.;
        let mut sp = 0.;
        for entry in list(&phase["blackboard"]) {
            let Some(n) = entry["value"].as_f64() else {
                continue;
            };
            match text(&entry["key"]).rsplit('.').next().unwrap_or_default() {
                "atk_raw_multi" => multiply(stats, "atkScale", 1. + n),
                "def_raw_multi" => multiply(stats, "defScale", 1. + n),
                "max_hp_raw_multi" => multiply(stats, "maxHpScale", 1. + n),
                "attack_speed" => add(stats, "attackSpeedAdd", n),
                "block_cnt" => add(stats, "blockAdd", n),
                "respawn_time" => multiply(stats, "respawnScale", n),
                "interval" => interval = n,
                "sp" => sp = n,
                "damage_resistance" if *profession == "MEDIC" => reduction = reduction.max(n),
                _ => {}
            }
        }
        if interval > 0. {
            add(stats, "spRecoveryAdd", sp / interval)
        }
    }
    reduction
}

pub(super) fn for_layer(
    ctx: &mut Context,
    tower: &Tower,
    opening: &Opening,
    id: &str,
    squad: &Value,
) -> Value {
    let squad = list(squad);
    let current = &ctx.data["tower"]["current"]["godCard"];
    let main = current["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(&opening.main)
        .to_owned();
    let sub = text(&current["subGodCardId"]).to_owned();
    let bonus = usize::from(matches!(main.as_str(), "card_tower_11" | "card_tower_16"));
    let cap = (bounded(&tower.config["equipmentCap"], 5, 1, 10) + bonus).min(10);
    let mut compositions = handoff(tower, id, squad, cap);
    if !compositions.is_empty() {
        let names: Vec<_> = compositions
            .iter()
            .map(|(id, parts)| format!("{} {}件", text(&tower.chars[id]["name"]), parts.len()))
            .collect();
        ctx.detail(format!("{id} 按作业估算接力装备，{}", names.join("、")));
    }
    let mut seen = BTreeSet::new();
    let mut runes = Vec::new();
    for card in [
        &tower.data["mainCards"][&main],
        &tower.data["subCards"][&sub],
    ] {
        for row in list(&card["runeData"]["runes"]) {
            let signature = json!([row["key"], row["selector"], row["blackboard"]]).to_string();
            if seen.insert(signature) {
                runes.push(row)
            }
        }
    }
    let mut operators = json!({});
    let mut reduction: f64 = 0.;
    let defaults = bounded(&tower.config["equipmentStacks"], 0, 0, 9);
    let active = active::Selection::new(tower, squad);
    for member in squad {
        let id = text(&member["charId"]);
        let profession = role(text(&member["profession"]));
        let stacks = bounded(
            &tower.config["equipmentStacksByProfession"][profession],
            defaults as i64,
            0,
            9,
        );
        let parts = compositions
            .entry(id.to_owned())
            .or_insert_with(|| vec![profession; (stacks + 1).min(cap)]);
        let mut stats = json!({});
        active.apply(&main, &mut stats, member, parts);
        reduction = reduction.max(equipment(tower, opening, &mut stats, parts));
        for row in &runes {
            rune(&mut stats, member, row)
        }
        tactical(&mut stats, text(&opening.tactical[profession]));
        if opening.tactical["MEDIC"] == "tatical_medic_01" {
            resistance(&mut stats, 0.1)
        }
        operators[id] = stats;
    }
    if reduction > 0. {
        for member in squad {
            resistance(&mut operators[text(&member["charId"])], reduction)
        }
    }
    json!({"operators":operators, "godCardId":main, "subGodCardId":sub, "tactical":opening.tactical,
        "equipmentPiecesByChar":compositions, "beginTs":ctx.now()})
}
