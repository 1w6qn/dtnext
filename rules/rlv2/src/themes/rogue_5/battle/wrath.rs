use super::*;

const OPERATORS: &[(&str, &str)] = &[(
    "selector.profession",
    "warrior|sniper|tank|medic|support|caster|special|pioneer",
)];

const ANIMATED: &[(&str, &str)] = &[("selector.tag", "animated")];

const CANDLE_BUFF: &str = "rogue_5_character_in_candle_holder_common_buff";

fn active_wrath<'a>(pkg: &'a Package, current: &Value) -> Vec<(&'a str, bool, &'a str)> {
    let mut seen = std::collections::BTreeSet::new();
    current["module"]["wrath"]["wraths"].array_items()
        .filter_map(|id| {
            let row = difficulty_effects::module_row(pkg, THEME, "Wrath", "WrathData", id.as_str()?)?;
            let group = row.nonempty_str("Group")?.strip_prefix("rogue_5_wrath_")?;
            let text = row.nonempty_str("FunctionDesc")?;
            seen.insert(group).then_some((group, row.bool("IsPacified") == Some(true), text))
        }).collect()
}

fn wrath_professions(text: &str) -> Option<String> {
    let names = text.strip_suffix("干员首次部署后立即受到便符附着")?;
    let professions = names.split('、')
        .map(|name| dtnext_rules_core::character::OperatorProfession::by_label(name).map(|role| role.ticket))
        .collect::<Option<Vec<_>>>()?;
    Some(professions.join("|"))
}

pub(super) fn wrath_runes(pkg: &Package, current: &Value) -> Vec<Value> {
    use difficulty_effects::decimal_after;
    let mut runes = Runes::new(THEME);
    for (group, pacified, desc) in active_wrath(pkg, current) {
        let desc = desc.replace('％', "%");
        let num = |before, unit| decimal_after(&desc, before, unit);
        let pct = |before| num(before, "%").map(|value| value / 100.0);
        match (group, pacified) {
            ("1", false) => {
                if let Some(professions) = wrath_professions(&desc) {
                    runes.targeted("rogue_5_character_first_deploy_with_enemy", &[("cnt", 1.0)],
                        &[("selector.profession", &professions), ("enemy_key", "enemy_2101_dyspll")]);
                }
            }
            ("1", true) => {
                if let Some(damage) = num("所有【化物】敌人每秒受到", "点伤害") {
                    runes.targeted("periodic_damage[enemy]", &[("damage", damage)], ANIMATED);
                }
            }
            ("2", first_only) => {
                let marker = if first_only { "首位干员部署费用" } else { "干员部署费用" };
                if let Some(cost) = num(marker, "") {
                    runes.emit("char_attribute_add", &[("cost", cost)], OPERATORS);
                    if first_only {
                        runes.targeted("rogue_5_first_character_create_card_buff_to_deck",
                            &[("value", -cost)], OPERATORS);
                    }
                }
            }
            ("4", true) => {
                if let Some(hp) = num("每场战斗获得", "点临时目标生命值") {
                    runes.attr("level_life_point_add", &[("value", hp)]);
                }
            }
            ("5", false) => {
                if let Some(sp) = num("所有我方干员部署时，流失", "%最大技力值") {
                    runes.targeted("rogue_5_character_deploy_lose_sp",
                        &[("prob", 1.0), ("sp", sp / 100.0)], OPERATORS);
                }
            }
            ("5", true) => {
                if let Some(sp) = pct("所有我方干员技力消耗") {
                    runes.emit("char_skill_cost_mul", &[("scale", 1.0 + sp)], OPERATORS);
                }
            }
            ("6", false) => {
                if let (Some(prob), Some(hp)) = (num("所有我方干员部署时，有", "%概率"), pct("最大生命值")) {
                    runes.targeted("rogue_5_character_deploy_attribute_down",
                        &[("prob", prob / 100.0), ("max_hp", hp)], OPERATORS);
                }
            }
            ("6", true) => {
                if let Some(hp) = pct("【伺烛客】生命值") {
                    runes.global(CANDLE_BUFF, &[("max_hp", hp)]);
                }
            }
            ("7", false) => {
                if let Some(damage) = num("所有敌人对非秉烛状态干员造成", "%额外伤害") {
                    runes.global("rogue_5_enemy_speg_weather", &[("damage_scale", 1.0 + damage / 100.0)]);
                }
            }
            ("7", true) => {
                if let Some(atk) = pct("【伺烛客】攻击力") {
                    runes.global(CANDLE_BUFF, &[("atk", atk)]);
                }
            }
            ("8", _) => {
                let marker = if pacified { "【化物】敌人攻击力" } else { "【化物】敌人生命值、攻击力" };
                if let Some(delta) = pct(marker) {
                    let factor = 1.0 + delta;
                    runes.targeted("enemy_atk_down", &[("atk", factor)], ANIMATED);
                    if !pacified {
                        runes.targeted("enemy_max_hp_down", &[("max_hp", factor)], ANIMATED);
                    }
                }
            }
            ("9", false) => {
                if let (Some(prob), Some(duration)) = (num("所有我方单位造成伤害后有", "%概率晕眩"), num("%概率晕眩", "秒")) {
                    runes.global("rogue_5_character_random_add_stun", &[("prob", prob / 100.0), ("duration", duration)]);
                }
            }
            ("9", true) => {
                if let Some(duration) = num("首次伤害时还会使敌方晕眩", "秒") {
                    runes.targeted("rogue_5_first_attack_with_stun", &[("duration", duration)], OPERATORS);
                }
            }
            ("10", _) => {
                if let (Some(prob), Some(duration)) = (num("所有敌方受到伤害后有", "%概率【沉睡】"), num("【沉睡】", "秒")) {
                    runes.global("rogue_5_enemy_take_damage_random_sleep", &[("prob", prob / 100.0), ("duration", duration)]);
                }
                if let Some(delta) = pct("所有敌方受到伤害+") {
                    for prefab in ["enemy_damage_scale[phy]", "enemy_damage_scale[mag]", "enemy_damage_scale[pure]"] {
                        runes.prefab("global_buff_stack_base_one", prefab, &[("damage_scale", 1.0 + delta)]);
                    }
                }
            }
            ("11", _) => {
                if desc.starts_with("所有干员形象不可见") {
                    // Same native appearance-only ability as Sami, Sarkaz
                    // and Blackstream. Unlike the combat invisibility flag,
                    // this does not change targeting or attackability.
                    runes.prefab("char_ability_new", "rogue_3_SetSpineColorBalck", &[]);
                }
                if pacified {
                    if let Some(cost) = num("初始部署费用", "") {
                        runes.attr("level_init_cost_add", &[("value", cost)]);
                    }
                }
            }
            ("12", _) => {
                let marker = if pacified { "所有干员每" } else { "所有岁阵营干员每" };
                if let Some(interval) = num(marker, "秒回复一点技力") {
                    let numbers = [("interval", interval), ("sp_value", 1.0)];
                    if pacified {
                        // This native template still counts deployed Sui
                        // operators but does not end on a non-Sui receiver.
                        let mut recipients = vec![("selector.side", "ally")];
                        recipients.extend_from_slice(OPERATORS);
                        runes.targeted("rogue_5_sp_recovery_with_tag[exclude_self]", &numbers, &recipients);
                    } else {
                        runes.targeted("rogue_5_sp_recovery_with_tag", &numbers, &[("selector.tag", "sui")]);
                    }
                }
            }
            _ => {}
        }
    }
    runes.entries
}

/// Fires on accepted scene landings, not on preview, option selection or replay.
pub(crate) fn wrath_on_nonbattle_entry(
    state: &mut PlayerState, pkg: &Package, current: &mut Value, sequence: i64,
) {
    let mut effects = buffs::BuffSet::default();
    let phase = buffs::Phase::Map.name();
    for (group, pacified, desc) in active_wrath(pkg, current) {
        if group != "4" || pacified {
            continue;
        }
        let desc = desc.replace('％', "%");
        let Some(prob) = difficulty_effects::decimal_after(&desc, "每进入一个非战斗节点，有", "%概率")
            .filter(|n| (0.0..=100.0).contains(n)) else { continue; };
        let Some(cost) = difficulty_effects::number_after(&desc, "目标生命值", "")
            .filter(|n| *n < 0) else { continue; };
        let mut buff = RelicBuff::scalar("node_entry_resource_cost", "prob", prob / 100.0);
        buff.entries.push(("hp".into(), Some(cost as f64), None));
        if desc.contains("%概率希望、目标生命值") {
            buff.entries.push(("hope".into(), Some(cost as f64), None));
        }
        effects.emit_once(phase, "rogue_5_wrath_4", 0, buff);
    }
    let mut rng = SeededRng::new(random::keyed(state, current, THEME, &format!("wrath|scene|{sequence}")));
    for buff in effects.iter(phase, "node_entry_resource_cost") {
        if !buff.num("prob").is_some_and(|prob| rng_chance(&mut rng, prob)) {
            continue;
        }
        let player = &mut current["player"];
        let cost = (buff.num("hp").unwrap_or_default() as i64).saturating_neg();
        let paid_hp = inventory::spend_hp_keep_one(state, THEME, player, cost);
        // 失去的是当前希望，不降低希望上限，也不透支之后的招募。
        if let Some(hope) = player.pointer_mut("/property/population").and_then(Value::as_object_mut) {
            let max = hope.field_i64("max").unwrap_or_default();
            let spent = hope.field_i64("cost").unwrap_or_default();
            let loss = (-(buff.num("hope").unwrap_or_default() as i64)).min(max.saturating_sub(spent).max(0));
            if loss > 0 {
                hope.insert("cost".into(), json!(spent.saturating_add(loss)));
            }
        }
        record_hp_cost(pkg, current, paid_hp);
    }
}
