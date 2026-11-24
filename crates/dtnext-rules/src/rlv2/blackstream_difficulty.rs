//! RL06 局内难度。初始生命等基础属性已由对应档位的 Init 行写入；
//! Difficulties 的单档附加条件累计生效，BossValue 则只读所选档。

use super::{RLV2_DETAILS, RLV2_TABLE, add_property_i64};
use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Value, json};

const THEME: &str = "rogue_6";
const DOG: &str = "enemy_2137_shsdgo";
const DOG_EXIT_EVENT: &str = "rogue_6_level_11";
const ORB: &str = "enemy_2148_shorbb";
const CHIMERA: &str = "enemy_2150_shchmr";
const REGIONS_ENTERED: &[&str] = &["rlv2", "run", "blackstreamRegionsEntered"];

#[derive(Default)]
pub(super) struct DifficultyEffects {
    pub(super) scrap_capacity_delta: i64,
    blur_exit: bool,
    pub(super) resident_camps: bool,
    pub(super) weather_grade: i64,
    floor_scale_pct: i64,
    floor_gold_pct: i64,
    low_grade_factors: Option<(f64, f64)>,
    enemy_hp_pct: i64,
    elite_atk_pct: i64,
    boss_resist_pct: i64,
    deployment_delta: i64,
    chimera_buff: bool,
    orb_buff: bool,
    dog_exit_cost: i64,
    dog_heal: bool,
    recruit_hope: [i64; 2],
    exit_scrap_disabled: bool,
    shop_refresh_surcharge: i64,
}

fn number_after(text: &str, prefix: &str, suffix: &str) -> Option<i64> {
    let (_, tail) = text.split_once(prefix)?;
    let tail = tail.trim_start();
    let rest = tail.strip_prefix(['+', '-']).unwrap_or(tail);
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || !rest[digits..].starts_with(suffix) {
        return None;
    }
    tail[..digits + tail.len() - rest.len()].parse().ok()
}

fn difficulty_rows(record: Record<'_>) -> impl Iterator<Item = Record<'_>> {
    record.list("Difficulties").into_iter().flat_map(|rows| {
        (0..rows.len()).filter_map(move |i| {
            let row = rows.table(i)?;
            Some(row.table("Value").unwrap_or(row))
        })
    })
}

impl DifficultyEffects {
    pub(super) fn for_run(pkg: &Package, current: &Value) -> Self {
        let game = &current["game"];
        if game["theme"].as_str() != Some(THEME) {
            return Self::default();
        }
        let (Some(mode @ ("NORMAL" | "MONTH_TEAM")), Some(grade)) =
            (game["mode"].as_str(), game["modeGrade"].as_i64())
        else {
            return Self::default();
        };
        let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
            return Self::default();
        };
        Self::for_mode(pkg, detail, mode, grade)
    }

    pub(super) fn for_mode(pkg: &Package, detail: Record<'_>, mode: &str, grade: i64) -> Self {
        let want_mode = super::mode_id(mode);
        let rows =
            || difficulty_rows(detail).filter(|row| row.i64("ModeDifficulty") == Some(want_mode));
        let Some(selected) = rows().find(|row| row.i64("Grade").unwrap_or(0) == grade) else {
            return Self::default();
        };
        let mut effects = Self {
            floor_scale_pct: selected.i64("BossValue").unwrap_or(0).max(0),
            ..Self::default()
        };
        // r450683：低档减益只在各自档位生效；实践者战斗环境按常规 0 档。
        effects.low_grade_factors = match grade {
            0 => Some((0.70, 0.60)),
            1 => Some((0.80, 0.80)),
            2 => Some((0.85, 0.85)),
            3 => Some((0.90, 0.90)),
            _ => None,
        };
        if mode != "NORMAL" {
            return effects;
        }
        // RL06 CustomizeData 给的是所选档的实托邦阶段，概率仍由 PRTS 对应阶段提供。
        effects.weather_grade = pkg
            .root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
            .and_then(|root| root.table("CustomizeData")?.table("Rl06"))
            .into_iter()
            .flat_map(difficulty_rows)
            .find(|row| {
                row.i64("ModeDifficulty") == Some(want_mode)
                    && row.i64("Grade").unwrap_or(0) == grade
            })
            .and_then(|row| match row.str("LeftWeatherDesc")? {
                "无" => Some(0),
                "早期" => Some(2),
                "中期" => Some(6),
                "晚期" => Some(12),
                _ => None,
            })
            .unwrap_or(grade);
        // 此表没有结构化的普通难度 buff。逐行读附加条件，不从 AddDesc
        // 的累计说明重复计入；素材名和 wire rune 由所属机制解释。
        for row in rows().filter(|row| row.i64("Grade").is_some_and(|g| (1..=grade).contains(&g))) {
            let desc = row.str("RuleDesc").unwrap_or_default().replace('％', "%");
            let value = |prefix, suffix| number_after(&desc, prefix, suffix).unwrap_or(0);
            effects.blur_exit |= desc.contains("【险路尽头】节点不再提前揭示");
            effects.resident_camps |= desc.contains("居民”据点");
            effects.scrap_capacity_delta += value("零件箱的初始容量", "");
            effects.elite_atk_pct += value("精英及领袖敌人攻击力", "%");
            effects.floor_gold_pct += value("进入下一区域时损失", "%的源石锭");
            effects.deployment_delta += value("可同时部署人数", "");
            effects.boss_resist_pct += value("领袖敌人受到的伤害降低", "%");
            effects.enemy_hp_pct += value("所有敌人最大生命", "%");
            effects.recruit_hope[0] += value("非初始招募五星干员的希望", "");
            effects.recruit_hope[1] += value("非初始招募六星干员的希望", "");
            effects.chimera_buff |= desc.contains("症结之核") && desc.contains("灼燃损伤");
            effects.orb_buff |= desc.contains("源阶方") && desc.contains("流失生命");
            effects.dog_exit_cost -= value("进入目标点后行动力", "");
            effects.dog_heal |= desc.contains("猎犬proto") && desc.contains("回复生命");
            effects.exit_scrap_disabled |= desc.contains("险路尽头不再获得加工品");
            effects.shop_refresh_surcharge += value("秘境行商和诡意行商刷新价格", "");
        }
        effects
    }

    pub(super) fn map_grade(&self) -> i64 {
        if self.resident_camps {
            4
        } else if self.blur_exit {
            3
        } else {
            0
        }
    }
}

pub(super) fn apply_floor_toll(pkg: &Package, current: &Value, player: &mut Value) {
    let pct = DifficultyEffects::for_run(pkg, current)
        .floor_gold_pct
        .clamp(0, 100);
    let gold = player
        .pointer("/property/gold")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let loss = (i128::from(gold) * i128::from(pct) / 100) as i64;
    add_property_i64(player, "gold", -loss);
}

/// 稀有度使用内容包下标（4 = 五星，5 = 六星）；初始区不加价。
pub(super) fn recruit_hope_surcharge(pkg: &Package, current: &Value, rarity: i64) -> i64 {
    if current
        .pointer("/player/cursor/zone")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        == 0
    {
        return 0;
    }
    match rarity {
        4 | 5 => DifficultyEffects::for_run(pkg, current).recruit_hope[(rarity - 4) as usize],
        _ => 0,
    }
}

pub(super) fn shop_refresh_surcharge(pkg: &Package, current: &Value) -> i64 {
    DifficultyEffects::for_run(pkg, current).shop_refresh_surcharge
}

pub(super) fn exit_scrap_disabled(pkg: &Package, current: &Value) -> bool {
    DifficultyEffects::for_run(pkg, current).exit_scrap_disabled
}

pub(super) fn final_exit_choice<'a>(pkg: &Package, current: &Value, choice: &'a str) -> &'a str {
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

pub(super) fn project_exit_choices(pkg: &Package, current: &Value, scene: &mut Value) {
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

/// 多元奇物组在包内列出全部形态；按等价难度选择满足门槛的最高档。
pub(super) fn relic_variant<'a>(pkg: &'a Package, current: &Value, id: &str) -> Option<&'a str> {
    let game = &current["game"];
    if game["theme"].as_str() != Some(THEME) || !id.starts_with("rogue_6_relic_legacy_") {
        return None;
    }
    let grade = game["equivalentGrade"]
        .as_i64()
        .or_else(|| game["modeGrade"].as_i64())
        .unwrap_or(0);
    let groups = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)?
        .list("DifficultyUpgradeRelicGroups")?;
    for group in (0..groups.len()).filter_map(|index| groups.table(index)) {
        let Some(rows) = group
            .table("Value")
            .and_then(|value| value.list("RelicData"))
        else {
            continue;
        };
        let entries = || (0..rows.len()).filter_map(|index| rows.table(index));
        if entries().any(|row| row.str("RelicId") == Some(id)) {
            return entries()
                .filter_map(|row| {
                    Some((row.i64("EquivalentGrade").unwrap_or(0), row.str("RelicId")?))
                })
                .filter(|(minimum, _)| *minimum <= grade)
                .max_by_key(|(minimum, _)| *minimum)
                .map(|(_, variant)| variant);
        }
    }
    None
}

pub(super) fn gain_relic(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    id: &str,
    now: i64,
) -> String {
    let variant = relic_variant(pkg, current, id);
    let id = variant.unwrap_or(id);
    if variant.is_some() {
        for buff in super::relic_buffs(pkg, THEME, id).unwrap_or_default() {
            if buff.key == "immediate_reward" {
                if let (Some(item), Some(count)) = (buff.text("id"), buff.num("count")) {
                    super::apply_resource_gain(&mut player["property"], &item, count as i64);
                }
            }
        }
    }
    super::gain_exploration_relic(state, current, THEME, id, now);
    id.to_owned()
}

pub(super) fn count_region_entry(
    state: &mut PlayerState,
    floor: i64,
    recalled: bool,
) -> Result<(), crate::RuleError> {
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

pub(super) fn dog_exit_count(report: &Value) -> i64 {
    let event = &report["battleData"]["stats"]["extraBattleInfo"];
    let matches = |key: &str| {
        key.strip_prefix("SIMPLE,")
            .and_then(|key| key.split_once(','))
            == Some((DOG, DOG_EXIT_EVENT))
    };
    let keyed = event
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| matches(key))
        .filter_map(|(_, value)| value.as_i64());
    let pairs = event
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["Key"].as_str().is_some_and(matches))
        .filter_map(|row| row["Value"].as_i64());
    if let Some(count) = keyed.chain(pairs).max() {
        return count.max(0);
    }
    report["battleData"]["stats"]["enemyStats"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| {
            let key = &entry["Key"];
            key["enemyId"].as_str() == Some(DOG)
                && (key["counterType"].as_str() == Some("REACH_EXIT")
                    || key["counterType"].as_i64() == Some(2))
        })
        .filter_map(|row| row["Value"].as_i64())
        .fold(0_i64, |sum, count| sum.saturating_add(count.max(0)))
}

/// 在候选对局扣除 AP；调用方随后提交 module.gridZone，待办耗尽仍走原追猎／黑潭返回路径。
pub(super) fn apply_battle_ap_penalty(pkg: &Package, current: &mut Value, dog_exits: i64) {
    if dog_exits <= 0 {
        return;
    }
    let cost = DifficultyEffects::for_run(pkg, current)
        .dog_exit_cost
        .max(0);
    if cost != 0 {
        if let Some(ap) = current.pointer_mut("/module/gridZone/stepRemain") {
            let remain = ap
                .as_i64()
                .unwrap_or(0)
                .saturating_sub(cost.saturating_mul(dog_exits));
            *ap = json!(remain.max(0));
        }
    }
}

fn rune(key: &str, numbers: &[(&str, f64)], texts: &[(&str, &str)]) -> Value {
    let blackboard: Vec<_> = texts
        .iter()
        .map(|(key, text)| json!({"key":key,"value":0,"valueStr":text}))
        .chain(
            numbers
                .iter()
                .map(|(key, value)| json!({"key":key,"value":value,"valueStr":null})),
        )
        .collect();
    json!({"key":key,"blackboard":blackboard})
}

fn global(prefab: &str, selector: (&str, &str), numbers: &[(&str, f64)]) -> Value {
    rune("global_buff_normal", numbers, &[("key", prefab), selector])
}

pub(super) fn battle_runes(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    zone: i64,
) -> Vec<Value> {
    let effects = DifficultyEffects::for_run(pkg, current);
    let mut runes = Vec::new();
    // r450683：含第一层、排除黑潭。特殊区域继承父层的倍率但不多叠一层。
    let parent = if (1000..=1005).contains(&zone) {
        zone
    } else {
        crate::ext::ext_get_i64(state, &["rlv2", "run", "gridPortal", "returnZone"]).unwrap_or(1000)
    };
    let depth = crate::ext::ext_get_i64(state, REGIONS_ENTERED)
        .unwrap_or(parent.saturating_sub(999))
        .clamp(1, 64) as i32;
    let floor_scale = (1.0 + effects.floor_scale_pct as f64 / 100.0).powi(depth);
    if let Some((atk, hp)) = effects.low_grade_factors {
        let selector = ("selector.profession", "none");
        runes.push(global("enemy_atk_down", selector, &[("atk", atk)]));
        runes.push(global("enemy_max_hp_down", selector, &[("max_hp", hp)]));
    } else {
        let hp = floor_scale * (1.0 + effects.enemy_hp_pct as f64 / 100.0);
        for role in ["NORMAL", "ELITE", "BOSS"] {
            let selector = ("selector.enemy_level_type", role);
            let role_atk = if role == "NORMAL" {
                1.0
            } else {
                1.0 + effects.elite_atk_pct as f64 / 100.0
            };
            let atk = floor_scale * role_atk;
            if atk != 1.0 {
                runes.push(global("enemy_atk_down", selector, &[("atk", atk)]));
            }
            if hp != 1.0 {
                runes.push(global("enemy_max_hp_down", selector, &[("max_hp", hp)]));
            }
        }
    }
    if effects.deployment_delta != 0 {
        runes.push(rune(
            "level_char_limit_add",
            &[("value", effects.deployment_delta as f64)],
            &[],
        ));
    }
    if effects.boss_resist_pct != 0 {
        runes.push(global(
            "enemy_damage_resistance[inf]",
            ("selector.enemy_level_type", "BOSS"),
            &[("damage_resistance", effects.boss_resist_pct as f64 / 100.0)],
        ));
    }
    if effects.chimera_buff {
        runes.push(global(
            "enemy_def_down",
            ("selector.enemy", CHIMERA),
            &[("def", 1.5)],
        ));
        runes.push(global(
            "rogue_6_level_13",
            ("selector.enemy", CHIMERA),
            &[("ep_damage_ratio", 0.1)],
        ));
    }
    if effects.orb_buff {
        runes.push(global(
            "enemy_max_hp_down",
            ("selector.enemy", ORB),
            &[("max_hp", 2.0)],
        ));
        runes.push(rune(
            "enemy_talent_blackboard_assign",
            &[("value", 100.0)],
            &[
                ("talent_key", "Aura"),
                ("key", "value_damage"),
                ("selector.enemy", ORB),
            ],
        ));
    }
    if effects.dog_exit_cost > 0 {
        runes.push(global(DOG_EXIT_EVENT, ("selector.enemy", DOG), &[]));
    }
    if effects.dog_heal {
        runes.push(global(
            "enemy_max_hp_down",
            ("selector.enemy", DOG),
            &[("max_hp", 1.5)],
        ));
        runes.push(global(
            "rogue_6_level_15",
            ("selector.enemy", DOG),
            &[("hp_ratio", 0.01)],
        ));
    }
    for id in current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flat_map(|slots| slots.values())
        .filter_map(|slot| slot["id"].as_str())
        .filter_map(|id| relic_variant(pkg, current, id))
    {
        runes.extend(
            super::relic_buffs(pkg, THEME, id)
                .unwrap_or_default()
                .into_iter()
                .filter(|buff| {
                    matches!(
                        buff.key.as_str(),
                        "char_attribute_add" | "char_attribute_mul" | "level_char_limit_add"
                    )
                })
                .map(|buff| {
                    let blackboard = buff.entries.into_iter().map(|(key, value, text)| {
                        json!({"key":key,"value":value.unwrap_or_default(),"valueStr":text})
                    }).collect::<Vec<_>>();
                    json!({"key":buff.key,"blackboard":blackboard})
                }),
        );
    }
    runes
}
