//! 界园场景的投钱检定。结果绑定本次待处理事件，确认后恢复场景流程。

use super::*;
use crate::rlv2::{battle_reward::grant_reward_item, choice::pinned_scene_content};

const PATH: &[&str] = &["rlv2", "run", "copperDivine"];

#[derive(Default)]
struct Coins {
    flower: usize,
    balance: usize,
    hazard: usize,
}

impl Coins {
    fn all(&self) -> Option<u16> {
        [(self.flower, 0), (self.hazard, 1), (self.balance, 2)]
            .into_iter()
            .find_map(|(count, suit)| (count >= 3).then_some(suit))
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Outcome {
    scene: String,
    options: Vec<String>,
    items: Vec<(String, i64)>,
    #[serde(skip)]
    relics: usize,
    #[serde(skip)]
    rare: bool,
    coins: usize,
    tickets: usize,
}

impl Outcome {
    fn follow(&mut self, family: &str, scene: u16, options: &[u16]) {
        self.scene = format!("scene_ro5_{family}_{scene}");
        self.options = options
            .iter()
            .map(|index| format!("choice_ro5_{family}_{index}"))
            .collect();
    }

    fn item(&mut self, id: &str, count: i64) {
        self.items.push((id.into(), count));
    }
}

fn selector(choice: &str) -> Option<(&str, u16)> {
    let (family, id) = choice.strip_prefix("choice_ro5_")?.rsplit_once('_')?;
    let id = id.parse().ok()?;
    match (family, id) {
        ("sacrifice1", 8 | 32)
        | ("chest", 4 | 5)
        | ("double4b", 4)
        | ("heaven1", 7)
        | ("heaven3", 5)
        | ("heaven5", 1)
        | ("bat9", 3)
        | ("ent3", 3..=5 | 15..=17 | 27..=29 | 38 | 40 | 41)
        | ("res6", 5 | 8..=12 | 16..=18)
        | ("ticket", 2)
        | ("spband", 7 | 11 | 32 | 48 | 53 | 56)
        | ("spband1", 6 | 10 | 26 | 36)
        | ("trash0" | "trash1" | "trash2" | "trash3" | "trash4" | "trash5", 3 | 4)
        | ("lokk16" | "lokk26" | "lokk36" | "lokk46" | "lokk56", 5 | 6) => Some((family, id)),
        _ => None,
    }
}

pub(in crate::rlv2) fn choice_available(
    current: &Value,
    player: &Value,
    choice: &str,
    description: &str,
) -> Option<bool> {
    if matches!(choice, "choice_ro5_heaven3_6" | "choice_ro5_heaven3_7") {
        return Some(true);
    }
    if lk(choice, 8) {
        return Some(true);
    }
    if choice == "choice_ro5_lokk56_10" {
        return Some(player["cursor"]["zone"].as_i64().is_some_and(|zone| {
            current["module"]["sky"]["zones"][zone.to_string()]["ap"]
                .as_i64()
                .unwrap_or(0)
                > 0
        }));
    }
    if matches!(choice, "choice_ro5_spband_35" | "choice_ro5_spband1_29") {
        return Some(player["property"]["hp"]["current"].as_i64().unwrap_or(0) > 5);
    }
    if lk_payment(choice) || lk(choice, 10) {
        return Some(crate::rlv2::choice_costs_affordable(
            current,
            player,
            description,
        ));
    }
    let gold = player["property"]["gold"].as_i64().unwrap_or(0);
    match choice {
        "choice_ro5_ent3_1" => return Some((10..20).contains(&gold)),
        "choice_ro5_ent3_14" => return Some((20..50).contains(&gold)),
        "choice_ro5_ent3_26" => return Some(gold >= 50),
        "choice_ro5_ent3_8" => return Some(gold >= 10),
        "choice_ro5_ent3_20" => return Some(gold >= 20),
        "choice_ro5_ent3_32" => return Some(gold >= 50),
        _ => {}
    }
    selector(choice)?;
    let required = [
        ("亥食灶", "rogue_5_relic_explore_10"),
        ("寅诗壶", "rogue_5_relic_explore_11"),
        ("申铸轮", "rogue_5_relic_explore_9"),
    ]
    .into_iter()
    .find_map(|(name, id)| {
        (description.starts_with("持有") && description.contains(name)).then_some(id)
    });
    let has = required.is_none_or(|id| {
        current["inventory"]["relic"]
            .as_object()
            .is_some_and(|relics| relics.values().any(|item| item["id"].as_str() == Some(id)))
    });
    Some(has && crate::rlv2::choice_costs_affordable(current, player, description))
}

fn result(coin: &Coins, family: &str, id: u16, outcome: &mut Outcome) -> u16 {
    let good = |pass, first| if pass { first } else { first + 1 };
    match (family, id) {
        ("double4b", 4) => {
            let pass = coin.hazard > 0;
            if pass {
                outcome.follow(family, 4, &[5]);
            } else {
                outcome.follow(family, 6, &[]);
            }
            good(pass, 1)
        }
        ("bat9", 3) => {
            let (divine, scene, next) = match (coin.flower > 0, coin.hazard) {
                (false, 0) => (4, 4, 5),
                (true, 0) => (3, 3, 4),
                (true, 1) => (5, 5, 6),
                (false, 1) => (6, 6, 7),
                (true, _) => (52, 7, 8),
                (false, _) => (53, 8, 9),
            };
            outcome.follow(family, scene, &[next]);
            divine
        }
        ("chest", 4 | 5) => {
            let pass = if id == 4 {
                coin.flower > 0
            } else {
                coin.hazard > 0
            };
            if pass && id == 4 {
                outcome.follow(family, 4, &[7]);
                outcome.relics = 2;
            } else if pass {
                outcome.follow(family, 5, &[]);
                outcome.relics = 1;
                outcome.rare = true;
            } else {
                outcome.follow(family, 6, &[6]);
            }
            good(pass, if id == 4 { 7 } else { 9 })
        }
        ("heaven1", 7) => {
            let pass = coin.flower >= 2;
            outcome.follow(family, 4, if pass { &[8] } else { &[9] });
            good(pass, 104)
        }
        ("heaven3", 5) => {
            let pass = coin.flower > 0;
            outcome.follow(
                family,
                if pass { 5 } else { 3 },
                if pass { &[6] } else { &[] },
            );
            good(pass, 102)
        }
        ("heaven5", 1) => {
            if coin.hazard > 0 {
                outcome.follow(family, 3, &[4]);
                15
            } else if coin.flower > 0 {
                outcome.follow(family, 5, &[7]);
                16
            } else {
                outcome.follow(family, 7, &[8]);
                17
            }
        }
        ("ent3", _) => {
            let (pass, first, success_scene, success_options, failure_scene, retry): (
                bool,
                u16,
                u16,
                &[u16],
                u16,
                &[u16],
            ) = match id {
                3 => (coin.balance > 0, 18, 3, &[6], 4, &[7, 38]),
                4 => (coin.hazard >= 2, 20, 5, &[10, 11, 12], 4, &[7, 38]),
                5 => (coin.flower >= 2, 22, 6, &[13], 4, &[7, 38]),
                15 => (coin.balance > 0, 40, 11, &[18], 12, &[19, 40]),
                16 => (coin.hazard >= 2, 42, 15, &[22, 23, 24], 12, &[19, 40]),
                17 => (coin.flower >= 2, 44, 16, &[25], 12, &[19, 40]),
                27 => (coin.balance > 0, 46, 18, &[30], 19, &[31, 41]),
                28 => (coin.hazard >= 2, 48, 20, &[34, 35, 36], 19, &[31, 41]),
                29 => (coin.flower >= 2, 50, 21, &[37], 19, &[31, 41]),
                38 => (coin.balance >= 2, 96, 6, &[13], 24, &[39]),
                40 => (coin.balance >= 2, 98, 16, &[25], 24, &[39]),
                _ => (coin.balance >= 2, 100, 21, &[37], 24, &[39]),
            };
            if pass {
                outcome.follow(family, success_scene, success_options);
            } else {
                outcome.follow(family, failure_scene, retry);
            }
            good(pass, first)
        }
        ("res6", _) => {
            let (first, success, option, requirement) = match id {
                5 => (54, 4, 6, coin.flower > 0),
                8 => (56, 4, 6, coin.balance >= 2),
                9 => (58, 4, 6, coin.hazard > 0),
                10 => (60, 8, 14, coin.flower > 0),
                11 => (62, 8, 14, coin.balance >= 2),
                12 => (64, 8, 14, coin.hazard > 0),
                16 => (66, 9, 19, coin.flower > 0),
                17 => (68, 9, 19, coin.balance >= 2),
                _ => (70, 9, 19, coin.hazard > 0),
            };
            if requirement {
                outcome.follow(family, success, &[option]);
            } else {
                outcome.follow(family, 7, &[13]);
            }
            good(requirement, first)
        }
        ("sacrifice1", 8) => {
            let pass = coin.flower >= 3;
            if pass {
                outcome.follow(family, 10, &[9, 13]);
            } else {
                outcome.follow(family, 33, &[31]);
            }
            good(pass, 106)
        }
        ("sacrifice1", 32) | ("spband", 7) | ("spband1", 6) => {
            let pass = coin.hazard >= 3;
            let (first, win, loss, swap, gold) = match family {
                "sacrifice1" => (111, 31, 33, 29, 31),
                "spband" => (113, 28, 30, 46, 51),
                _ => (113, 17, 26, 34, 35),
            };
            if pass {
                outcome.follow(family, win, &[swap]);
            } else {
                outcome.follow(family, loss, &[gold]);
            }
            good(pass, first)
        }
        ("ticket", 2) | ("spband", 11) | ("spband1", 10) => {
            let divine = if coin.hazard > 0 {
                1
            } else if coin.flower > 0 {
                0
            } else {
                2
            };
            let ((flower, flower_options), (hazard, hazard_options), (balance, balance_options)): (
                (u16, &[u16]),
                (u16, &[u16]),
                (u16, &[u16]),
            ) = match family {
                "ticket" => ((2, &[4]), (4, &[6]), (6, &[8])),
                "spband" => ((7, &[13, 15]), (9, &[15]), (10, &[16])),
                _ => ((6, &[12, 14]), (8, &[14]), (9, &[15])),
            };
            let (scene, options) = [
                (flower, flower_options),
                (hazard, hazard_options),
                (balance, balance_options),
            ][divine];
            outcome.follow(family, scene, options);
            if family == "ticket" {
                108 + divine as u16
            } else {
                115 + divine as u16
            }
        }
        ("spband", 32) | ("spband1", 26) => {
            let result = if coin.flower >= 3 {
                118
            } else if coin.hazard >= 3 {
                119
            } else if coin.flower >= 2 {
                120
            } else if coin.hazard >= 2 {
                121
            } else if coin.balance >= 2 {
                122
            } else {
                123
            };
            let base = if family == "spband" { 36 } else { 30 };
            let option = base
                + if result <= 119 {
                    0
                } else if result <= 122 {
                    1
                } else {
                    2
                };
            outcome.follow(family, if family == "spband" { 22 } else { 20 }, &[option]);
            result
        }
        ("spband", 48) | ("spband1", 36) => {
            if family == "spband" {
                outcome.follow(family, 32, &[49, 50]);
            } else {
                outcome.follow(family, 28, &[37, 38]);
            }
            124
        }
        ("spband", 53 | 56) => {
            let all = coin.all();
            let (next, option) = match (id, all) {
                (53, Some(_)) => (37, 54),
                (56, Some(_)) => (40, 57),
                (53, None) => (37, 55),
                _ => (40, 55),
            };
            outcome.follow(family, next, &[option]);
            if id == 53 {
                all.map_or(128, |suit| 125 + suit)
            } else {
                all.map_or(132, |suit| 129 + suit)
            }
        }
        _ if family.starts_with("lokk") => {
            let pass = if id == 5 {
                coin.flower > 0
            } else {
                coin.hazard > 0
            };
            if pass {
                outcome.follow(
                    family,
                    if id == 5 { 4 } else { 5 },
                    if id == 5 { &[7] } else { &[8, 9] },
                );
            } else {
                outcome.follow(family, 6, &[10]);
            }
            let tier = family.as_bytes()[4] as u16 - b'1' as u16;
            let first = if tier == 0 { 11 } else { 24 + 4 * (tier - 1) };
            good(pass, first + 2 * (id - 5))
        }
        _ => {
            let pass = if id == 3 {
                coin.flower > 0
            } else {
                coin.hazard > 0
            };
            let tier = family.as_bytes()[5] as u16 - b'0' as u16;
            outcome.follow(family, if pass { 3 } else { 4 }, &[]);
            match tier {
                0 if pass => outcome.relics = 1,
                0 => outcome.coins = 1,
                1 => outcome.item(GOLD, if pass { 12 } else { 8 }),
                2 => outcome.item("rogue_5_hpmax", if pass { 5 } else { 3 }),
                3 => outcome.item("rogue_5_hp", if pass { 7 } else { 5 }),
                4 => outcome.item("rogue_5_shield", if pass { 6 } else { 4 }),
                _ => outcome.tickets = if pass { 2 } else { 1 },
            }
            good(pass, 72 + 4 * tier + 2 * (id - 3))
        }
    }
}

fn relic_pool(detail: &Record<'_>, current: &Value, rare: bool) -> Vec<String> {
    let held: BTreeSet<_> = current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flat_map(|relics| relics.values().filter_map(|item| item["id"].as_str()))
        .collect();
    records(detail, "Items")
        .into_iter()
        .filter_map(|(id, row)| {
            (row.i64("Type") == Some(9)
                && !held.contains(id)
                && row
                    .i64("Rarity")
                    .is_some_and(|rarity| rarity >= if rare { 3 } else { 2 })
                && !id.starts_with("rogue_5_relic_final_")
                && !id.starts_with("rogue_5_relic_explore_"))
            .then(|| id.to_owned())
        })
        .collect()
}

fn coin_counts<'a>(
    pkg: &Package,
    coins: &BTreeMap<&str, Record<'_>>,
    bag: &Map<String, Value>,
    indexes: impl IntoIterator<Item = &'a String>,
) -> Result<Coins, RuleError> {
    let mut counts = Coins::default();
    for index in indexes {
        let coin = bag[index]["id"]
            .as_str()
            .and_then(|id| coins.get(id))
            .ok_or_else(|| RuleError::internal("钱盒记录了未知通宝"))?;
        let suit = coin
            .i64("LuckyLevel")
            .and_then(|v| pkg.enum_name("enum__Torappu_RoguelikeCopperLuckyLevel", v));
        let all = coin.bool("IsAllLuckyLevel") == Some(true);
        counts.flower += usize::from(all || suit == Some("HIGH"));
        counts.balance += usize::from(all || suit == Some("MID"));
        counts.hazard += usize::from(all || suit == Some("LOW"));
    }
    Ok(counts)
}

pub(in crate::rlv2) fn project_options(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    scene: &mut Value,
) {
    let Some(options) = scene["choices"].as_object_mut() else {
        return;
    };
    if let Some(status) = options.get_mut("choice_ro5_lokk56_2") {
        *status = json!(i64::from(qualifies_for_yan_gate(pkg, current)));
    }
    let flower = "choice_ro5_chest_4";
    let hazard = "choice_ro5_chest_5";
    if !(options.contains_key(flower) || options.contains_key(hazard)) {
        return;
    }
    let Some(module) = document(pkg, "Copper") else {
        return;
    };
    let Some(bag) = current["module"]["copper"]["bag"].as_object() else {
        return;
    };
    let coins = records(&module, "CopperData");
    let Ok(count) = coin_counts(pkg, &coins, bag, bag.keys()) else {
        return;
    };
    for (choice, count) in [(flower, count.flower), (hazard, count.hazard)] {
        if let Some(status) = options.get_mut(choice) {
            *status = json!(i64::from(count > 0));
        }
    }
    let candidates = if options.contains_key(flower) {
        [1, 2, 11]
    } else {
        [8, 9, 12]
    };
    let active: Vec<_> = candidates
        .into_iter()
        .map(|n| format!("choice_ro5_chest_{n}"))
        .filter(|id| options.get(id).and_then(Value::as_i64) == Some(1))
        .collect();
    let pool = relic_pool(detail, current, false);
    let start = current["game"]["start"].as_i64().unwrap_or(0);
    let random_seed = seed(start, THEME, &format!("chest|{}", player["cursor"]));
    for (id, relic) in active
        .into_iter()
        .zip(pick_n(random_seed, &pool, 3.min(pool.len())))
    {
        scene["choiceAdditional"][id]["rewards"] = json!([{"id":relic,"count":1,"type":"ITEM"}]);
    }
}

fn qualifies_for_yan_gate(pkg: &Package, current: &Value) -> bool {
    use crate::char_ops::{CHARACTER_TABLE, CHARS_CONTAINER};
    let has_yan = |record: &Record<'_>| record.str("NationId") == Some("yan");
    current["troop"]["chars"]
        .as_object()
        .into_iter()
        .flat_map(|chars| chars.values())
        .filter_map(|char| char["charId"].as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|id| pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id))
        .filter(|record| {
            has_yan(record)
                || record.table("MainPower").as_ref().is_some_and(has_yan)
                || record.list("SubPower").is_some_and(|powers| {
                    (0..powers.len())
                        .filter_map(|i| powers.table(i))
                        .any(|power| has_yan(&power))
                })
        })
        .take(4)
        .count()
        >= 4
}

pub(in crate::rlv2) fn begin(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    scene: &Value,
    choice: &str,
    next_scene: &str,
    now: i64,
) -> Result<Option<Value>, RuleError> {
    let Some((family, id)) = selector(choice) else {
        return Ok(None);
    };
    let module = document(pkg, "Copper").ok_or_else(|| RuleError::internal("通宝内容缺失"))?;
    let coins = records(&module, "CopperData");
    let bag = current["module"]["copper"]["bag"]
        .as_object()
        .filter(|bag| !bag.is_empty())
        .ok_or_else(|| RuleError::bad_request("钱盒里没有通宝"))?;
    let seq = next_event_index(state)?;
    let random_seed = seed(now, THEME, &format!("divine|{choice}|{seq}"));
    let indexes: Vec<_> = bag.keys().cloned().collect();
    if family == "chest" {
        let held = coin_counts(pkg, &coins, bag, bag.keys())?;
        if (id == 4 && held.flower == 0) || (id == 5 && held.hazard == 0) {
            return Err(RuleError::bad_request("钱盒里没有检定要求的币制"));
        }
    }
    let inventory = &current["inventory"]["consumable"];
    let count = 3
        + inventory["rogue_5_draw_number"].as_i64().unwrap_or(0)
        + inventory["rogue_5_copper_draw_num"].as_i64().unwrap_or(0);
    let copper = pick_n(
        random_seed,
        &indexes,
        (count.clamp(1, 6) as usize).min(indexes.len()),
    );
    let counts = coin_counts(pkg, &coins, bag, &copper)?;
    let mut outcome = Outcome {
        scene: next_scene.into(),
        ..Default::default()
    };
    let number = result(&counts, family, id, &mut outcome);
    let divine_event_id = format!("rogue_5_copperEve_{number}");
    if !records(&module, "CopperDivineData").contains_key(divine_event_id.as_str()) {
        return Err(RuleError::internal("投钱检定的结果配置缺失"));
    }
    if family == "chest" && id == 4 && counts.flower > 0 {
        let hinted: BTreeSet<_> = [1, 2, 11]
            .into_iter()
            .filter_map(|option| {
                scene["choiceAdditional"][format!("choice_ro5_chest_{option}")]["rewards"][0]["id"]
                    .as_str()
            })
            .collect();
        if !hinted.is_empty() {
            outcome.relics = 0;
            for id in hinted {
                outcome.item(id, 1);
            }
        }
    }
    if outcome.relics > 0 {
        let pool = relic_pool(detail, current, outcome.rare);
        for id in pick_n(random_seed ^ 1, &pool, outcome.relics.min(pool.len())) {
            outcome.item(&id, 1);
        }
    }
    if outcome.scene.is_empty() {
        outcome.scene = scene["id"].as_str().unwrap_or_default().to_owned();
    }
    super::agent::record_draw(state, choice)?;
    let result = CopperDraw {
        hit_reason: copper.iter().map(|id| (id.clone(), 0)).collect(),
        copper,
        divine_event_id,
        exchange_info: Vec::new(),
    };
    let event = draw_event(state, &result)?;
    let index = event["index"]
        .as_str()
        .ok_or_else(|| RuleError::internal("投钱检定编号缺失"))?;
    crate::ext::ext_set(state, &[PATH, &[index]].concat(), json!(outcome))?;
    Ok(Some(event))
}

pub(super) fn pending(state: &mut PlayerState, event: &Value) -> bool {
    event["index"]
        .as_str()
        .is_some_and(|index| crate::ext::ext_get(state, &[PATH, &[index]].concat()).is_some())
}

pub(in crate::rlv2) fn next_scene(
    pkg: &Package,
    current: &Value,
    choice: &str,
    now: i64,
    event: &str,
) -> Option<&'static str> {
    let draw = seed(now, THEME, &format!("divine-scene|{choice}|{event}"));
    let succeeds = rng_chance(&mut SeededRng::new(draw), 0.5);
    Some(match choice {
        "choice_ro5_spband_31" => "scene_ro5_spband_36",
        "choice_ro5_spband1_25" => "scene_ro5_spband1_31",
        "choice_ro5_spband_58" => "scene_ro5_spband_38",
        "choice_ro5_chest_3" => {
            let module = document(pkg, "Copper")?;
            let coins = records(&module, "CopperData");
            let bag = current["module"]["copper"]["bag"].as_object()?;
            let counts = coin_counts(pkg, &coins, bag, bag.keys()).ok()?;
            if counts.flower > 0 && (counts.hazard == 0 || succeeds) {
                "scene_ro5_chest_2"
            } else {
                "scene_ro5_chest_3"
            }
        }
        "choice_ro5_ent3_7" if succeeds => "scene_ro5_ent3_9",
        "choice_ro5_ent3_19" if succeeds => "scene_ro5_ent3_14",
        "choice_ro5_ent3_31" if succeeds => "scene_ro5_ent3_23",
        "choice_ro5_ent3_7" | "choice_ro5_ent3_19" | "choice_ro5_ent3_31" => "scene_ro5_ent3_7",
        _ => return None,
    })
}

fn grant(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    item: &str,
    count: i64,
    now: i64,
) -> Result<(), RuleError> {
    if item == "rogue_5_sky_ap" {
        super::super::portal::change_sky_ap(current, player, count)?;
    } else {
        grant_reward_item(
            state,
            pkg,
            THEME,
            detail,
            player,
            current,
            &json!({"id":item,"count":count}),
            now,
        )?;
    }
    Ok(())
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    event: &Value,
    now: i64,
) -> Result<bool, RuleError> {
    let Some(index) = event["index"].as_str() else {
        return Ok(false);
    };
    let path = &[PATH, &[index]].concat();
    let Some(outcome) = crate::ext::ext_get(state, path) else {
        return Ok(false);
    };
    let outcome: Outcome =
        serde_json::from_value(outcome).map_err(|_| RuleError::internal("投钱检定状态无效"))?;
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("界园内容缺失"))?;
    let mut player = current["player"].take();
    let existing = player["pending"].as_array().map_or(0, Vec::len);
    for (id, count) in outcome.items {
        grant(state, pkg, &detail, current, &mut player, &id, count, now)?;
    }
    if outcome.coins > 0 {
        let module = document(pkg, "Copper").ok_or_else(|| RuleError::internal("通宝内容缺失"))?;
        let coins = records(&module, "CopperData");
        let mut rng = SeededRng::new(seed(now, THEME, &format!("divine-coin|{index}")));
        for _ in 0..outcome.coins {
            let id = random_coin(pkg, &coins, "", "", &mut rng)
                .ok_or_else(|| RuleError::internal("投钱检定的随机通宝内容缺失"))?;
            offer_coin(state, pkg, current, &mut player, id, now)?;
        }
    }
    grant_ticket(
        state,
        pkg,
        &detail,
        current,
        &mut player,
        now,
        index,
        outcome.tickets,
    )?;
    let mut scene = pinned_scene_content(&detail, current, &player, &outcome.scene);
    let options = if outcome.options.is_empty() {
        vec!["choice_leave".into()]
    } else {
        outcome.options
    };
    scene["choices"] = json!(
        options
            .iter()
            .map(|id| (
                id.clone(),
                i64::from(crate::rlv2::scene_choice_available_id(
                    current, &player, &detail, id
                ))
            ))
            .collect::<BTreeMap<_, _>>()
    );
    scene["choiceAdditional"] = json!(
        options
            .into_iter()
            .map(|id| (id, json!({"rewards":[]})))
            .collect::<BTreeMap<_, _>>()
    );
    let seq = next_event_index(state)?;
    set_event_seq(state, seq + 1)?;
    let pending = player["pending"]
        .as_array_mut()
        .ok_or_else(|| RuleError::internal("界园事件队列缺失"))?;
    let index = pending.len().saturating_sub(existing);
    pending.insert(
        index,
        pending_event("SCENE", seq + 1, json!({"scene":scene})),
    );
    current["player"] = player;
    crate::ext::ext_remove(state, path)?;
    Ok(true)
}

fn grant_ticket(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
    event: &str,
    professions: usize,
) -> Result<(), RuleError> {
    if professions == 0 {
        return Ok(());
    }
    let ids = if professions >= 2 {
        [
            "rogue_5_recruit_ticket_double_2",
            "rogue_5_recruit_ticket_double_3",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    } else {
        profession_tickets()
    };
    let id = &ids[rng_below(&mut SeededRng::new(seed(now, THEME, event)), ids.len())];
    grant(state, pkg, detail, current, player, id, 1, now)
}

fn profession_tickets() -> Vec<String> {
    [
        "pioneer", "warrior", "tank", "sniper", "caster", "support", "medic", "special",
    ]
    .into_iter()
    .map(|name| format!("rogue_5_recruit_ticket_{name}"))
    .collect()
}

pub(in crate::rlv2) fn battle_stage(choice: &str, now: i64, event: &str) -> Option<String> {
    let id = match choice {
        "choice_ro5_bat9_4" => "ro5_t_9_a",
        "choice_ro5_bat9_6" => "ro5_t_9_b",
        "choice_ro5_bat9_7" => "ro5_t_9_c",
        "choice_ro5_bat9_8" => "ro5_e_t_9_b",
        "choice_ro5_bat9_9" => "ro5_e_t_9_c",
        "choice_ro5_bat9_5" => {
            return Some(format!(
                "ro5_n_4_{}",
                1 + rng_below(&mut SeededRng::new(seed(now, THEME, event)), 6)
            ));
        }
        _ => return None,
    };
    Some(id.into())
}

fn lk(choice: &str, option: u16) -> bool {
    let Some((family, id)) = choice
        .strip_prefix("choice_ro5_")
        .and_then(|s| s.rsplit_once('_'))
    else {
        return false;
    };
    matches!(family, "lokk16" | "lokk26" | "lokk36" | "lokk46" | "lokk56")
        && id.parse() == Ok(option)
}

fn lk_payment(choice: &str) -> bool {
    choice == "choice_ro5_lokk56_3" || (lk(choice, 4) && choice != "choice_ro5_lokk56_4")
}

pub(in crate::rlv2) fn trial_failure(scene: &str) -> bool {
    scene
        .strip_prefix("scene_ro5_")
        .and_then(|scene| scene.rsplit_once('_'))
        .is_some_and(|(family, step)| {
            step == "9" && matches!(family, "lokk16" | "lokk26" | "lokk36" | "lokk46" | "lokk56")
        })
}

pub(in crate::rlv2) fn followup(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    choice: &str,
    now: i64,
    event: &str,
) -> Result<bool, RuleError> {
    if choice == "choice_ro5_lokk56_2" {
        if !qualifies_for_yan_gate(pkg, current) {
            return Err(RuleError::bad_request("需要招募至少四名炎国阵营干员"));
        }
        let wrath = match grade(current) {
            12.. => "rogue_5_wrath_12_c",
            6..=11 => "rogue_5_wrath_12_b",
            _ => "rogue_5_wrath_12_a",
        };
        gain_wrath(state, pkg, current, wrath)?;
        return Ok(true);
    }
    let mut rng = SeededRng::new(seed(now, THEME, &format!("divine-reward|{choice}|{event}")));
    let relics = match choice {
        "choice_ro5_spband_1" | "choice_ro5_spband1_1" | "choice_ro5_lokk56_20" => 1,
        "choice_ro5_lokk16_2"
        | "choice_ro5_lokk56_4"
        | "choice_ro5_lokk56_11"
        | "choice_ro5_lokk56_12"
        | "choice_ro5_lokk56_13" => 2,
        "choice_ro5_res6_4" | "choice_ro5_res6_13" | "choice_ro5_heaven3_4" => 1,
        "choice_ro5_ent3_10" | "choice_ro5_ent3_13" => 2,
        "choice_ro5_ent3_22" | "choice_ro5_ent3_25" | "choice_ro5_spband_57" => 3,
        "choice_ro5_ent3_35" | "choice_ro5_ent3_37" => 6,
        _ if lk(choice, 12) => 1,
        _ if lk(choice, 1) && !matches!(choice, "choice_ro5_lokk16_1" | "choice_ro5_lokk56_1") => 2,
        _ => 0,
    };
    if relics > 0 {
        let pool = relic_pool(detail, current, false);
        for id in pick_n(rng.next_f64().to_bits(), &pool, relics.min(pool.len())) {
            grant(state, pkg, detail, current, player, &id, 1, now)?;
        }
        return Ok(true);
    }
    match choice {
        "choice_ro5_spband_33"
        | "choice_ro5_spband1_27"
        | "choice_ro5_spband_34"
        | "choice_ro5_spband1_28"
        | "choice_ro5_spband_35"
        | "choice_ro5_spband1_29" => {
            let pool = match choice {
                "choice_ro5_spband_34" | "choice_ro5_spband1_28" => {
                    let gold = player["property"]["gold"].as_i64().unwrap_or(0);
                    grant(state, pkg, detail, current, player, GOLD, -gold, now)?;
                    "pool_reroll_copper_high"
                }
                "choice_ro5_spband_35" | "choice_ro5_spband1_29" => {
                    grant(state, pkg, detail, current, player, "rogue_5_hp", -5, now)?;
                    "pool_reroll_copper_low"
                }
                _ => "",
            };
            super::agent::reroll_coins(state, pkg, current, player, pool, &mut rng, now)?;
        }
        "choice_ro5_spband_2" | "choice_ro5_spband1_2" => {
            grant_ticket(state, pkg, detail, current, player, now, event, 1)?;
        }
        "choice_ro5_spband_49" | "choice_ro5_spband1_37" => {
            let pool = relic_pool(detail, current, false);
            for id in pick_n(rng.next_f64().to_bits(), &pool, 3.min(pool.len())) {
                grant(state, pkg, detail, current, player, &id, 1, now)?;
            }
            grant(
                state,
                pkg,
                detail,
                current,
                player,
                "rogue_5_population",
                3,
                now,
            )?;
            grant(state, pkg, detail, current, player, TICKET, 3, now)?;
        }
        "choice_ro5_ent3_1" | "choice_ro5_ent3_8" | "choice_ro5_ent3_14" | "choice_ro5_ent3_20"
        | "choice_ro5_ent3_26" | "choice_ro5_ent3_32" => {
            let cost = match choice {
                "choice_ro5_ent3_1" | "choice_ro5_ent3_8" => 10,
                "choice_ro5_ent3_14" | "choice_ro5_ent3_20" => 20,
                _ => 50,
            };
            grant(state, pkg, detail, current, player, GOLD, -cost, now)?;
        }
        "choice_ro5_double4b_5" | "choice_ro5_heaven5_4" => {
            let id = if choice == "choice_ro5_double4b_5" {
                "rogue_5_copper_S_4_a"
            } else {
                "rogue_5_copper_U_3_a"
            };
            grant(state, pkg, detail, current, player, id, 1, now)?;
        }
        "choice_ro5_ticket_1" | "choice_ro5_spband_10" | "choice_ro5_spband1_9" => {
            let inventory = &mut current["inventory"];
            let limit = inventory["stashRecruitLimit"].as_i64().unwrap_or(0);
            inventory["stashRecruitLimit"] = json!(limit.saturating_add(1).min(15));
            grant_ticket(state, pkg, detail, current, player, now, event, 1)?;
        }
        "choice_ro5_ticket_4"
        | "choice_ro5_spband_13"
        | "choice_ro5_spband1_12"
        | "choice_ro5_ticket_6" => {
            let inventory = &mut current["inventory"];
            let initial = inventory["stashRecruit"].as_array().map_or(0, Vec::len);
            let cap = inventory["stashRecruitLimit"]
                .as_i64()
                .unwrap_or(0)
                .clamp(0, 15) as usize;
            let reroll = choice == "choice_ro5_ticket_6";
            let mut stash = if reroll {
                Vec::new()
            } else {
                inventory["stashRecruit"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            };
            let count = if reroll {
                initial
            } else {
                cap.saturating_sub(initial)
            };
            let pool: Vec<_> = records(detail, "StashableTickets")
                .into_values()
                .filter_map(|entry| entry.str("StashedTicketId"))
                .map(str::to_owned)
                .collect();
            let fallback: Vec<_> = profession_tickets()
                .into_iter()
                .map(|ticket| format!("{ticket}_candle"))
                .collect();
            let pool = if pool.is_empty() { &fallback } else { &pool };
            stash.extend((0..count).map(|_| json!(pool[rng_below(&mut rng, pool.len())])));
            inventory["stashRecruit"] = json!(stash);
        }
        "choice_ro5_ticket_8" | "choice_ro5_spband_16" | "choice_ro5_spband1_15" => {
            grant(state, pkg, detail, current, player, GOLD, 4, now)?;
            grant_ticket(state, pkg, detail, current, player, now, event, 1)?;
        }
        "choice_ro5_heaven5_8" => {
            grant(state, pkg, detail, current, player, GOLD, 10, now)?;
            grant(state, pkg, detail, current, player, TICKET, 1, now)?;
        }
        "choice_ro5_heaven3_6" | "choice_ro5_heaven3_7" => {
            let cost = player["property"]["gold"].as_i64().unwrap_or(0).clamp(0, 5);
            grant(state, pkg, detail, current, player, GOLD, -cost, now)?;
            grant(
                state,
                pkg,
                detail,
                current,
                player,
                "rogue_5_relic_final_3",
                1,
                now,
            )?;
        }
        "choice_ro5_sacrifice1_29" | "choice_ro5_spband_46" | "choice_ro5_spband1_34" => {
            let catalog = records(detail, "Items");
            let slots: Vec<_> = current["inventory"]["relic"]
                .as_object()
                .into_iter()
                .flat_map(|relics| relics.iter())
                .filter_map(|(slot, item)| {
                    let id = item["id"].as_str()?;
                    (catalog.get(id)?.i64("Type") == Some(9)
                        && !id.starts_with("rogue_5_relic_final_"))
                    .then(|| slot.clone())
                })
                .collect();
            let pool = relic_pool(detail, current, false);
            let count = slots.len().min(pool.len());
            for (slot, replacement) in
                slots
                    .into_iter()
                    .take(count)
                    .zip(pick_n(rng.next_f64().to_bits(), &pool, count))
            {
                current["inventory"]["relic"]
                    .as_object_mut()
                    .ok_or_else(|| RuleError::internal("界园收藏品状态缺失"))?
                    .remove(&slot);
                state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", &slot])?;
                grant(state, pkg, detail, current, player, &replacement, 1, now)?;
            }
        }
        _ if lk(choice, 7) => {
            grant(state, pkg, detail, current, player, GOLD, 10, now)?;
        }
        _ if lk_payment(choice) => {
            grant(state, pkg, detail, current, player, GOLD, -5, now)?;
        }
        _ if lk(choice, 8) => {
            let before = player["property"]["hp"]["max"].as_i64().unwrap_or(1);
            player["property"]["hp"]["max"] = json!(before.saturating_sub(1).max(1));
            clamp_hp_current(player);
            grant(
                state,
                pkg,
                detail,
                current,
                player,
                "rogue_5_shield",
                4,
                now,
            )?;
        }
        _ if lk(choice, 10) => {
            grant(
                state,
                pkg,
                detail,
                current,
                player,
                "rogue_5_sky_ap",
                -1,
                now,
            )?;
            crate::rlv2::training::spent(state, current, "spZoneSteps", 1)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

pub(in crate::rlv2) fn scene_options(scene: &str) -> Option<Vec<String>> {
    let (family, step) = scene.strip_prefix("scene_ro5_")?.rsplit_once('_')?;
    let options: &[u16] = match (family, step) {
        ("double4b", "enter") => &[1, 2, 3],
        ("double4b", "3") => &[4],
        ("double4b", "4") => &[5],
        ("chest", "enter") => &[3],
        ("chest", "2") => &[1, 2, 4, 11],
        ("chest", "3") => &[8, 9, 5, 12],
        ("chest", "6") => &[6],
        ("heaven1", "4") => &[8, 9],
        ("heaven3", "enter") => &[1, 2, 4, 5],
        ("heaven3", "2") => &[3],
        ("heaven3", "5") => &[6],
        ("heaven5", "3") => &[4],
        ("heaven5", "5") => &[7],
        ("heaven5", "7") => &[8],
        ("bat9", "enter") => &[1, 2],
        ("bat9", "1") => &[3],
        ("ent3", "2") => &[3, 4, 5],
        ("ent3", "enter") => &[1, 14, 26, 2],
        ("ent3", "9") => &[8, 9],
        ("ent3", "10") => &[15, 16, 17],
        ("ent3", "14") => &[20, 21],
        ("ent3", "17") => &[27, 28, 29],
        ("ent3", "23") => &[32, 33],
        ("res6", "enter") => &[1, 2, 3, 4],
        ("res6", "1") => &[5, 8, 9],
        ("res6", "2") => &[10, 11, 12],
        ("res6", "3") => &[16, 17, 18],
        ("ticket", "enter") => &[1, 2, 3],
        ("ticket", "1" | "2") => &[4],
        ("ticket", "4") => &[6],
        ("ticket", "6") => &[8],
        ("sacrifice1", "enter") => &[1, 5, 8, 32],
        ("sacrifice1", "10") => &[9, 13],
        ("sacrifice1", "12") => &[11, 13],
        ("sacrifice1", "19") => &[18, 19],
        ("lokk16", "enter") => &[1, 3, 4, 11],
        ("lokk26" | "lokk36" | "lokk46", "enter") => &[2, 3, 4, 11],
        ("lokk56", "enter") => &[1, 2, 3, 19],
        ("lokk16", "1") => &[2],
        ("lokk26" | "lokk36" | "lokk46", "1") => &[1],
        ("lokk56", "1") => &[11],
        ("lokk16" | "lokk26" | "lokk36" | "lokk46", "10") => &[12],
        ("lokk56", "10") => &[20],
        ("lokk16" | "lokk26" | "lokk36" | "lokk46" | "lokk56", "3") => &[5, 6],
        ("lokk16" | "lokk26" | "lokk36" | "lokk46" | "lokk56", "4") => &[7],
        ("lokk16" | "lokk26" | "lokk36" | "lokk46" | "lokk56", "5") => &[8, 9],
        ("lokk16" | "lokk26" | "lokk36" | "lokk46" | "lokk56", "6") => &[10],
        ("lokk16" | "lokk26" | "lokk36" | "lokk46" | "lokk56", "2" | "7" | "8" | "9" | "11") => {
            return Some(vec!["choice_leave".into()]);
        }
        ("trash0" | "trash1" | "trash2" | "trash3" | "trash4" | "trash5", "enter") => &[1, 2, 3, 4],
        ("spband", "5") => &[10, 11, 12],
        ("spband1", "4") => &[9, 10, 11],
        ("spband", "2") => &[23, 24],
        ("spband", "20") => &[28, 29],
        ("spband", "27") => &[41, 42],
        ("spband", "28") => &[44, 45],
        ("spband", "14") => &[20, 21],
        ("spband1", "13") => &[19, 20],
        ("spband", "6") => &[13],
        ("spband1", "5") => &[12],
        ("spband", "8" | "11" | "12") => &[14],
        ("spband1", "7" | "10" | "11") => &[13],
        ("spband" | "spband1" | "sacrifice1", _) => return Some(vec!["choice_leave".into()]),
        _ => return None,
    };
    Some(
        options
            .iter()
            .map(|n| format!("choice_ro5_{family}_{n}"))
            .collect(),
    )
}
