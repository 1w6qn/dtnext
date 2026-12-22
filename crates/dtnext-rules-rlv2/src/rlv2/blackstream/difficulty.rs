//! Difficulties 的附加条件累计生效，BossValue 只读所选档。

use crate::rlv2::content::RogueTables;
use super::super::add_property_i64;
use dtnext_rules_core::prelude::*;
use crate::rlv2::runes::Runes;

const THEME: &str = "rogue_6";
const DOG: &str = "enemy_2137_shsdgo";
const DOG_EXIT_EVENT: &str = "rogue_6_level_11";
const REGIONS_ENTERED: &[&str] = &["rlv2", "run", "blackstreamRegionsEntered"];

#[derive(Default)]
pub(in crate::rlv2) struct DifficultyEffects(std::sync::Arc<crate::rlv2::difficulty_effects::Effects>);

impl DifficultyEffects {
    pub(in crate::rlv2) fn for_run(pkg: &Package, current: &Value) -> Self {
        let game = &current["game"];
        if game["theme"].as_str() != Some(THEME) {return Self::default();}
        let (Some(mode),Some(grade))=(game["mode"].as_str(),game["modeGrade"].as_i64()) else {return Self::default();};
        Self::for_mode(pkg,mode,grade)
    }
    pub(in crate::rlv2) fn for_mode(pkg:&Package,mode:&str,grade:i64)->Self {
        if !matches!(mode,"NORMAL"|"MONTH_TEAM") {return Self::default();}
        Self(crate::rlv2::difficulty_effects::at(pkg,THEME,mode,grade))
    }
    pub(in crate::rlv2) fn blur_exit(&self)->bool {self.0.enabled("exit.blur")}
    pub(in crate::rlv2) fn resident_camps(&self)->bool {self.0.enabled("camp.resident")}
    pub(in crate::rlv2) fn weather_grade(&self)->i64 {self.0.count("weather.phase")}
}

pub(in crate::rlv2) fn apply_floor_toll(pkg: &Package, current: &Value, player: &mut Value) {
    let pct = DifficultyEffects::for_run(pkg, current)
        .0.count("floor.goldLoss")
        .clamp(0, 100);
    let gold = player["property"]["gold"].i64_or_zero()
        .max(0);
    let loss = (i128::from(gold) * i128::from(pct) / 100) as i64;
    add_property_i64(player, "gold", -loss);
}

pub(in crate::rlv2) fn exit_scrap_disabled(pkg: &Package, current: &Value) -> bool {
    DifficultyEffects::for_run(pkg, current).0.enabled("exit.noScrap")
}

pub(in crate::rlv2) fn final_exit_choice<'a>(pkg: &Package, current: &Value, choice: &'a str) -> &'a str {
    let without_scrap = match choice {
        "choice_ro6_final1_1" => "choice_ro6_final1_6",
        "choice_ro6_final1_5" => "choice_ro6_final1_7",
        _ => return choice,
    };
    if exit_scrap_disabled(pkg, current) {
        without_scrap
    } else {
        choice
    }
}

pub(in crate::rlv2) fn project_exit_choices(pkg: &Package, current: &Value, scene: &mut Value) {
    for source in ["choice_ro6_final1_1", "choice_ro6_final1_5"] {
        let target = final_exit_choice(pkg, current, source);
        if target == source {
            continue;
        }
        for field in ["choices", "choiceAdditional"] {
            if let Some(map) = scene[field].as_object_mut() {
                if let Some(value) = map.remove(source) {
                    map.insert(target.to_owned(), value);
                }
            }
        }
    }
}

pub(in crate::rlv2) fn relic_variant<'a>(pkg: &'a Package, current: &Value, id: &str) -> Option<&'a str> {
    let game = &current["game"];
    if game["theme"].as_str() != Some(THEME) || !id.starts_with("rogue_6_relic_legacy_") {
        return None;
    }
    let grade = game["equivalentGrade"]
        .as_i64()
        .or_else(|| game["modeGrade"].as_i64())
        .unwrap_or(0);
    let groups = pkg.rogue_detail(THEME)?
        .list("DifficultyUpgradeRelicGroups")?;
    for group in groups.records() {
        let Some(rows) = group
            .table("Value")
            .and_then(|value| value.list("RelicData"))
        else {
            continue;
        };
        let entries = || rows.records();
        if entries().any(|row| row.str("RelicId") == Some(id)) {
            return entries()
                .filter_map(|row| {
                    Some((row.i64_or_zero("EquivalentGrade"), row.str("RelicId")?))
                })
                .filter(|(minimum, _)| *minimum <= grade)
                .max_by_key(|(minimum, _)| *minimum)
                .map(|(_, variant)| variant);
        }
    }
    None
}

pub(in crate::rlv2) fn count_region_entry(
    state: &mut PlayerState,
    floor: i64,
    recalled: bool,
) -> RuleResult {
    let count = if floor == 1 && !recalled {
        1
    } else {
        crate::ext::ext_get_i64(state, REGIONS_ENTERED)
            .unwrap_or(floor - 1 + i64::from(recalled))
            .saturating_add(1)
    };
    crate::ext::ext_set_i64(state, REGIONS_ENTERED, count)?;
    Ok(())
}

pub(in crate::rlv2) fn dog_exit_count(report: &Value) -> i64 {
    let event = &report["battleData"]["stats"]["extraBattleInfo"];
    let matches = |key: &str| {
        key.strip_prefix("SIMPLE,")
            .and_then(|key| key.split_once(','))
            == Some((DOG, DOG_EXIT_EVENT))
    };
    let keyed = event.object_entries()
        .filter(|(key, _)| matches(key))
        .filter_map(|(_, value)| value.as_i64());
    let pairs = event.array_items()
        .filter(|row| row["Key"].as_str().is_some_and(matches))
        .filter_map(|row| row["Value"].as_i64());
    if let Some(count) = keyed.chain(pairs).max() {
        return count.max(0);
    }
    report["battleData"]["stats"]["enemyStats"].array_items()
        .filter(|entry| {
            let key = &entry["Key"];
            key["enemyId"].as_str() == Some(DOG)
                && (key["counterType"].as_str() == Some("REACH_EXIT")
                    || key["counterType"].as_i64() == Some(2))
        })
        .filter_map(|row| row["Value"].as_i64())
        .fold(0_i64, |sum, count| sum.saturating_add(count.max(0)))
}

pub(in crate::rlv2) fn apply_battle_ap_penalty(pkg: &Package, current: &mut Value, dog_exits: i64) {
    if dog_exits <= 0 {
        return;
    }
    let cost = (-DifficultyEffects::for_run(pkg,current).0.count("dog.exit")).max(0);
    if cost != 0 {
        if let Some(ap) = current.pointer_mut("/module/gridZone/stepRemain") {
            let remain = ap.i64_or_zero()
                .saturating_sub(cost.saturating_mul(dog_exits));
            *ap = json!(remain.max(0));
        }
    }
}

pub(in crate::rlv2) fn battle_runes(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    zone: i64,
) -> Vec<Value> {
    let effects = DifficultyEffects::for_run(pkg, current).0;
    let mut runes = Runes::new(THEME);
    // 特殊区域继承父层的倍率，不多叠一层。
    let parent = if (1000..=1005).contains(&zone) {
        zone
    } else {
        crate::ext::ext_get_i64(state, &["rlv2", "run", "gridPortal", "returnZone"]).unwrap_or(1000)
    };
    let depth = crate::ext::ext_get_i64(state, REGIONS_ENTERED)
        .unwrap_or(parent.saturating_sub(999))
        .clamp(1, 64) as i32;
    let floor_atk = (1.0 + effects.fraction("floor.atk")).powi(depth);
    let floor_hp = (1.0 + effects.fraction("floor.hp")).powi(depth);
    let profile = crate::rlv2::buffs::View::new(THEME).with_package(pkg).with_current(current);
    let low = effects.indexed.then(|| profile.amount("battle","blackstream.lowAtk").zip(profile.amount("battle","blackstream.lowHp"))).flatten();
    if let Some((atk, hp)) = low {
        let selector = ("selector.profession", "none");
        runes.targeted("enemy_atk_down", &[("atk", atk)], &[selector]);
        runes.targeted("enemy_max_hp_down", &[("max_hp", hp)], &[selector]);
    } else {
        let hp = floor_hp * (1.0 + effects.fraction("enemy.hp"));
        for role in ["NORMAL", "ELITE", "BOSS"] {
            let selector = ("selector.enemy_level_type", role);
            let role_atk = if role == "NORMAL" {
                1.0
            } else {
                1.0 + effects.fraction("elite.atk")
            };
            let atk = floor_atk * role_atk;
            if atk != 1.0 {
                runes.targeted("enemy_atk_down", &[("atk", atk)], &[selector]);
            }
            if hp != 1.0 {
                runes.targeted("enemy_max_hp_down", &[("max_hp", hp)], &[selector]);
            }
        }
    }
    if effects.enabled("deploy") {
        runes.attr("level_char_limit_add", &[("value", effects.count("deploy") as f64)]);
    }
    if effects.enabled("boss.resist") {
        runes.targeted(
            "enemy_damage_resistance[inf]",
            &[("damage_resistance", effects.fraction("boss.resist"))],
            &[("selector.enemy_level_type", "BOSS")],
        );
    }
    crate::rlv2::difficulty_effects::custom_runes(pkg, THEME, &effects, "", &mut runes);
    if effects.count("dog.exit") < 0 {
        runes.targeted(DOG_EXIT_EVENT, &[], &[("selector.enemy", DOG)]);
    }
    for id in current["inventory"]["relic"].object_values()
        .filter_map(|slot| slot["id"].as_str())
        .filter_map(|id| relic_variant(pkg, current, id))
    {
        runes.entries.extend(
            super::super::relic_buffs(pkg, THEME, id)
                .unwrap_or_default()
                .into_iter()
                .filter(|buff| {
                    matches!(
                        buff.key.as_str(),
                        "char_attribute_add" | "char_attribute_mul" | "level_char_limit_add"
                    )
                })
                .map(super::super::RelicBuff::into_rune),
        );
    }
    runes.entries
}
