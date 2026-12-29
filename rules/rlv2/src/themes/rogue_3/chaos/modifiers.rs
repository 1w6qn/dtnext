use super::*;

fn portal_ranged_damage_distance(pkg: &Package, current: &Value, zone: i64) -> Option<f32> {
    let region = current["map"]["zones"][zone.to_string()]["id"].as_str()?;
    let detail = pkg.rogue_detail(THEME)?;
    let text = detail.dict_record("Zones", region)?.nonempty_str("BuffDescription")?;
    let tail = text.split_once("对距离")?.1;
    let distance = if let Some(color) = tail.strip_prefix("<color=") {
        let (amount, rest) = color.split_once('>')?.1.split_once("</color>")?;
        rest.starts_with("或以上的敌人").then_some(amount.strip_suffix('格')?)?
    } else {
        tail.split_once("格或以上的敌人")?.0
    };
    distance.parse::<f32>().ok().filter(|n| n.is_finite() && *n > 0.0)
}

pub(crate) fn battle_runes(pkg: &Package, current: &Value, zone: i64) -> Vec<Value> {
    let difficulty = difficulty_effects::current(pkg, current);
    let normal = current["game"]["mode"].as_str() == Some("NORMAL");
    let mut runes = Runes::new(THEME);
    if normal {
        let zone_level = if (1..=7).contains(&zone) {
            zone
        } else {
            current
                .pointer(&format!("/map/zones/{zone}/id"))
                .and_then(Value::as_str)
                .and_then(|id| {
                    id.strip_prefix("zone_s_")?
                        .split('_')
                        .next()?
                        .parse::<i64>()
                        .ok()
                })
                .unwrap_or(1)
        };
        if difficulty.enabled("floor.atk") || difficulty.enabled("floor.hp") {
            for _ in 0..zone_level {
                for (source,prefab,attr) in [
                    ("floor.atk","enemy_atk_down","atk"),("floor.hp","enemy_max_hp_down","max_hp")
                ] {
                    if difficulty.enabled(source) {
                        runes.global(prefab,&[(attr,1.0+difficulty.fraction(source))]);
                    }
                }
            }
        }
        let atk = 1.0 + difficulty.fraction("enemy.atk");
        let hp = 1.0 + difficulty.fraction("enemy.hp");
        let def = 1.0 + difficulty.fraction("enemy.def");
        for kind in ["NORMAL", "ELITE", "BOSS"] {
            let atk = atk + if kind == "ELITE" { difficulty.fraction("elite.atk") } else { 0.0 };
            let resistance = -difficulty.fraction("enemy.resist")
                - if kind == "BOSS" { difficulty.fraction("boss.resist") } else { 0.0 }
                - if kind != "NORMAL" { difficulty.fraction("elite.resist") } else { 0.0 };
            for (attr, prefab, v, base) in [
                ("atk", "enemy_atk_down", atk, 1.0),
                ("max_hp", "enemy_max_hp_down", hp, 1.0),
                ("def", "enemy_def_down", def, 1.0),
                (
                    "damage_resistance",
                    "enemy_damage_resistance[inf]",
                    resistance,
                    0.0,
                ),
            ] {
                if v > base {
                    let mut rune = runes::encode(THEME, "global_buff_normal", &[("key", prefab)], &[(attr, v)]);
                    rune["blackboard"]
                        .as_array_mut()
                        .expect("战斗黑板")
                        .push(json!({"key":"selector.enemy_level_type","valueStr":kind}));
                    runes.entries.push(rune);
                }
            }
        }
        if difficulty.enabled("deploy") {
            runes.attr("level_char_limit_add", &[("value", difficulty.count("deploy") as f64)]);
        }
    }
    if zone != 6 {
        let groups = super::super::story::active_road_buffs(pkg, current).into_iter().flatten()
            .filter(|buff| buff.key == "level_hidden_group_enable")
            .filter_map(|buff| buff.text("key").filter(|group| !group.is_empty()))
            .collect::<std::collections::BTreeSet<_>>();
        for group in groups {
            runes.prefab("level_hidden_group_enable", &group, &[]);
        }
    }
    if has_paradigm(current, "rogue_3_chaos_2_a") || has_paradigm(current, "rogue_3_chaos_2") {
        let deeper = has_paradigm(current, "rogue_3_chaos_2_a");
        runes.global(
            "rogue_3_blackfog[random_tile]",
            &[
                ("cnt", if deeper { 8.0 } else { 4.0 }),
                ("attack_speed", if deeper { -75.0 } else { -50.0 }),
                ("rogue_3_blackfog[enemy].attack_speed", 0.0),
            ],
        );
    }
    if has_paradigm(current, "rogue_3_chaos_3") || has_paradigm(current, "rogue_3_chaos_3_a") {
        let deeper = has_paradigm(current, "rogue_3_chaos_3_a");
        let factor = if deeper { 1.2 } else { 1.15 };
        runes.global(
            "enemy_attr_final[tag]",
            &[
                ("max_hp", factor),
                ("move_speed", factor),
                ("attack_speed", if deeper { 20.0 } else { 0.0 }),
            ],
        );
    }
    if has_paradigm(current, "rogue_3_chaos_7") || has_paradigm(current, "rogue_3_chaos_7_a") {
        let ratio = if has_paradigm(current, "rogue_3_chaos_7_a") {
            0.6
        } else {
            0.3
        };
        runes.global("deploy_damage", &[("hp_ratio", ratio)]);
    }
    if has_paradigm(current, "rogue_3_chaos_9_a") {
        runes.global("enemy_max_hp_down", &[("max_hp", 1.10)]);
    }
    if has_paradigm(current, "rogue_3_chaos_6_a") {
        runes.attr("level_cost_increase_time_mul", &[("scale", 1.0 / 0.6)]);
    } else if has_paradigm(current, "rogue_3_chaos_6") {
        runes.attr("level_cost_increase_time_mul", &[("scale", 1.0 / 0.8)]);
    }
    if has_paradigm(current, "rogue_3_chaos_10") || has_paradigm(current, "rogue_3_chaos_10_a") {
        runes.prefab("char_ability_new", "rogue_3_SetSpineColorBalck", &[]);
        if has_paradigm(current, "rogue_3_chaos_10_a") {
            runes.attr("char_cost_add", &[("value", 1.0)]);
        }
    }
    let band = View::new(THEME).with_package(pkg).with_current(current).bands(Phase::Battle, false);
    for buff in band.into_buffs().filter(|b| matches!(b.key.as_str(), "level_char_limit_add" | "char_attribute_mul")) {
        let params: Vec<_> = buff.entries.iter().filter_map(|(key, value, _)| Some((key.as_str(), (*value)?))).collect();
        runes.attr(&buff.key, &params);
    }
    match crate::rogue_3_story::portal_variation(current, &zone.to_string()) {
        Some("variation_1") => {
            runes.attr("char_attribute_mul", &[("atk", 0.3), ("max_hp", 0.3)]);
            runes.global(
                "rogue_3_blackfog[random_tile]",
                &[
                    ("cnt", 12.0),
                    ("attack_speed", -50.0),
                    ("rogue_3_blackfog[enemy].attack_speed", 0.0),
                ],
            );
        }
        Some("variation_2") => {
            runes.attr("char_attribute_mul", &[("atk", -0.4)]);
            // CheckDistance 的半径包含边界。取相邻的较小 f32，使恰好两格走增伤分支。
            if let Some(distance) = portal_ranged_damage_distance(pkg, current, zone) {
                let mut rune = runes::encode(
                    THEME, "global_buff_normal", &[("key", "damage_scale[type]")],
                    &[
                        ("range_radius", f64::from(distance.next_down())),
                        ("damage_resistance", -1.0),
                        ("physical", 1.0),
                        ("magical", 1.0),
                        ("pure", 1.0),
                        ("element", 1.0),
                    ],
                );
                rune["blackboard"]
                    .as_array_mut()
                    .expect("战斗符文黑板应为数组")
                    .push(json!({"key":"selector.side","value":0,"valueStr":"enemy"}));
                runes.entries.push(rune);
            }
        }
        Some("variation_3") => {
            runes.attr("level_char_limit_add", &[("value", -4.0)]);
            runes.attr("char_attribute_mul", &[("respawn_time", -0.8)]);
        }
        Some("variation_4") => {
            runes.attr("char_skill_cost_mul", &[("scale", 0.7)]);
            runes.prefab("char_ability_new", "AutoSkillTrigger", &[]);
        }
        Some("variation_5") => {
            runes.attr("enemy_attribute_mul", &[("move_speed", -0.5)]);
            runes.attr(
                "enemy_attribute_add",
                &[
                    ("def", 800.0),
                    ("magic_resistance", 30.0),
                    ("mass_level", 1.0),
                ],
            );
        }
        _ => {}
    }
    runes.entries
}
