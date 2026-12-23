use crate::rlv2::runtime::pending::EventKind;
use dtnext_rules_core::some_or;
use super::*;
use crate::rlv2::battle_reward::RunRewards;
use crate::rlv2::economy::{ResourceQuote, SpendKind};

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
    #[serde(default, skip_serializing_if="Option::is_none")]
    reward_seed: Option<u64>,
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
    pkg: Option<&Package>,
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    choice: &str,
    description: &str,
) -> Option<bool> {
    if choice == "choice_ro5_lokk56_2" {
        return pkg.map(|pkg| qualifies_for_yan_gate(pkg, current));
    }
    if matches!(choice, "choice_ro5_heaven3_6" | "choice_ro5_heaven3_7") {
        return Some(true);
    }
    if lk(choice, 8) {
        return Some(shield_trade(description).is_some_and(|(hp, _)| {
            ResourceQuote::single(SpendKind::HpMax { clamp: true }, hp)
                .is_ok_and(|quote| quote.can_pay_parts(player, current))
        }));
    }
    if choice == "choice_ro5_lokk56_10" {
        return Some(player["cursor"]["zone"].as_i64().is_some_and(|zone| {
            current["module"]["sky"]["zones"][zone.to_string()]["ap"].i64_or_zero()
                > 0
        }));
    }
    if matches!(choice, "choice_ro5_spband_35" | "choice_ro5_spband1_29") {
        return Some(player["property"]["hp"]["current"].i64_or_zero() > 5);
    }
    if lk_payment(choice) || lk(choice, 10) {
        return Some(crate::rlv2::choice_costs_affordable(
            current,
            player,
            description,
        ));
    }
    let gold = player["property"]["gold"].i64_or_zero();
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
    if let Some((flower, minimum)) = held_suit_limit(detail, choice) {
        let allowed = pkg.map(|pkg| holds_suit(pkg, current, flower, minimum).unwrap_or(false));
        if allowed == Some(false) {
            return Some(false);
        }
    }
    let required = [
        ("亥食灶", "rogue_5_relic_explore_10"),
        ("寅诗壶", "rogue_5_relic_explore_11"),
        ("申铸轮", "rogue_5_relic_explore_9"),
    ]
    .into_iter()
    .find_map(|(name, id)| {
        (description.starts_with("持有") && description.contains(name)).then_some(id)
    });
    let has = required.is_none_or(|id| has_relic(current, id));
    Some(has && crate::rlv2::choice_costs_affordable(current, player, description))
}

fn shield_trade(description: &str) -> Option<(i64, i64)> {
    let (life, shield) = description.strip_prefix("消耗<@ro5.lose>")?
        .split_once("</>目标生命值上限，获得<@ro5.get>")?;
    let life = life.parse().ok().filter(|&amount| amount > 0)?;
    let shield = shield.strip_suffix("</>护盾，通过本节点")?.parse().ok().filter(|&amount| amount > 0)?;
    Some((life, shield))
}

// Participation checks possession; the subsequent draw still decides success.
fn held_suit_limit(detail: &Record<'_>, choice: &str) -> Option<(bool, usize)> {
    let row = detail.dict_record("Choices", choice)?;
    let locked = row.str("LockedCoverDesc")?.strip_prefix("（持有至少<@ro5.lose>")?;
    let (minimum, suit) = locked.split_once("</>枚")?;
    let flower = match suit {
        "花钱时可选）" => true,
        "厉钱时可选）" => false,
        _ => return None,
    };
    Some((flower, minimum.parse().ok().filter(|&amount| amount > 0)?))
}

fn holds_suit(pkg: &Package, current: &Value, flower: bool, minimum: usize) -> RuleResult<bool> {
    let module = document(pkg, "Copper").or_bad_request("原包缺少通宝目录")?;
    let bag = current["module"]["copper"]["bag"].as_object().or_bad_request("通宝钱盒缺失")?;
    let coins = records(&module, "CopperData");
    let held = coin_counts(pkg, &coins, bag, bag.keys())?;
    Ok(if flower { held.flower } else { held.hazard } >= minimum)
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
            // The selected native result describes this branch's immediate
            // award. The choice table does not carry the quantity.
            good(pass, 72 + 4 * tier + 2 * (id - 3))
        }
    }
}

/// Apply the original result copy only for the direct-award families. Other
/// results may refer to an item actually claimed by a following scene choice;
/// those rows are checked but never granted a second time here.
fn check_native_result(
    pkg: &Package, module: &Record<'_>, event: &str, family: &str, choice: u16,
    outcome: &mut Outcome,
) -> RuleResult {
    let row = module.dict_record("CopperDivineData", event)
        .or_bad_request("原包缺少此次投钱检定结果")?;
    let kind = row.i64("DivineType").and_then(|number| {
        pkg.enum_name("enum__Torappu_RoguelikeCopperDivineType", number)
    });
    let result = row.i64("ResultType").and_then(|number| {
        pkg.enum_name("enum__Torappu_RoguelikeCopperDivineResultType", number)
    });
    let group = row.nonempty_str("GroupId").and_then(|key| key.strip_prefix("rogue_5_coppergame_"))
        .and_then(|number| number.parse::<u16>().ok()).filter(|&number| number > 0);
    RuleError::reject_if(row.str("EventId") != Some(event) || kind != Some("EVENT")
        || !matches!(result, Some("GOOD" | "BAD" | "NORMAL")) || group.is_none(),
        "原包投钱检定的结果身份或类别不一致")?;

    if let Some(tier) = family.strip_prefix("trash").and_then(|name| name.parse::<u16>().ok()) {
        let expected_group = 34 + 2 * tier + (choice - 3);
        RuleError::reject_if(group != Some(expected_group) || !matches!(result, Some("GOOD" | "BAD")),
            "原包投钱检定的即时奖励组不一致")?;
        let text = row.nonempty_str("ShowDesc").or_bad_request("原包缺少投钱即时奖励说明")?;
        match text {
            "可以招募随机2个职业的干员" => outcome.tickets = 2,
            "可以招募一名随机职业的干员" => outcome.tickets = 1,
            _ => {
                let effect = text.strip_prefix("获得了").or_bad_request("原包投钱即时奖励无法确认")?;
                let (count, suffix) = effect.split_at(effect.find(|c: char| !c.is_ascii_digit())
                    .or_bad_request("原包投钱即时奖励缺少资源")?);
                let count = count.parse::<i64>().ok().filter(|&count| count > 0)
                    .or_bad_request("原包投钱即时奖励数量无效")?;
                match suffix {
                    "个随机收藏品" => outcome.relics = usize::try_from(count)
                        .map_err(|_| RuleError::bad_request("收藏品数量超出范围"))?,
                    "个随机通宝" => outcome.coins = usize::try_from(count)
                        .map_err(|_| RuleError::bad_request("通宝数量超出范围"))?,
                    "源石锭" => outcome.item(GOLD, count),
                    "目标生命值上限" => outcome.item("rogue_5_hpmax", count),
                    "目标生命值" => outcome.item("rogue_5_hp", count),
                    "护盾" => outcome.item("rogue_5_shield", count),
                    _ => return Err(RuleError::bad_request("原包投钱即时奖励资源无法确认")),
                }
            }
        }
    }
    Ok(())
}

fn coin_counts<'a>(
    pkg: &Package,
    coins: &BTreeMap<&str, Record<'_>>,
    bag: &Map<String, Value>,
    indexes: impl IntoIterator<Item = &'a String>,
) -> RuleResult<Coins> {
    let mut counts = Coins::default();
    for index in indexes {
        let coin = bag[index]["id"]
            .as_str().and_then(|id| coins.get(id)).or_internal("钱盒记录了未知通宝")?;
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
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    scene: &mut Value,
    config: Option<&RunPoolConfig>,
) {
    let options = some_or!(scene["choices"].as_object_mut(), return);
    if let Some(status) = options.get_mut("choice_ro5_lokk56_2") {
        *status = json!(i64::from(qualifies_for_yan_gate(pkg, current)));
    }
    let flower = "choice_ro5_chest_4";
    let hazard = "choice_ro5_chest_5";
    if !(options.contains_key(flower) || options.contains_key(hazard)) {
        return;
    }
    let module = some_or!(document(pkg, "Copper"), return);
    let bag = some_or!(current["module"]["copper"]["bag"].as_object(), return);
    let coins = records(&module, "CopperData");
    let drawable_indexes = bag.iter().filter_map(|(index, item)| drawable(detail, item).then_some(index));
    let Ok(count) = coin_counts(pkg, &coins, bag, drawable_indexes) else {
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
        [9, 10, 12]
    };
    let active: Vec<_> = candidates
        .into_iter()
        .map(|n| format!("choice_ro5_chest_{n}"))
        .filter(|id| options.get(id).and_then(Value::as_i64) == Some(1))
        .collect();
    let pool = rogue_5_mechanics::relic_pool(state, detail, current, false);
    let Some(visit)=exploration::cursor_visit_key(player) else {return};
    let Ok(run)=random::RunRandom::load(state) else {return};
    let random_seed=run.derive(random::RngDomain::Reward,&[THEME,&visit,"chest-exhibition"]);
    for (id, relic) in active
        .into_iter()
        .zip(pick_pool_n(random_seed, &pool, 3, config, PoolKind::ItemRelic))
    {
        // Reopening the same menu must not replace a reward already shown.
        let frozen=&mut scene["choiceAdditional"][id]["rewards"];
        if frozen.is_null() || frozen.as_array().is_some_and(Vec::is_empty) {
            *frozen=json!([{"id":relic,"count":1,"type":"ITEM"}]);
        }
    }
}

fn qualifies_for_yan_gate(pkg: &Package, current: &Value) -> bool {
    use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
    let has_yan = |record: &Record<'_>| record.str("NationId") == Some("yan");
    let Some(detail) = pkg.rogue_detail(THEME) else { return false; };
    // The original accepted ticket result is retained after recruitment; it
    // remains evidence when that operator is dispatched or no longer present.
    current["inventory"]["recruit"].object_values()
        .filter(|ticket| ticket["state"].as_i64() == Some(2))
        .filter(|ticket| ticket["id"].as_str().is_some_and(|id| {
            detail.dict_record("RecruitTickets", id).is_some()
                && recruit::custom_ticket_effect(pkg, &detail, id).is_none()
        }))
        .filter_map(|ticket| {
            let result = ticket.get("result")?;
            (result.field_bool("isUpgrade") != Some(true) && result.field_bool("isCure") != Some(true))
                .then(|| result["charId"].as_str()).flatten()
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|id| pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id))
        .filter(|record| {
            has_yan(record)
                || record.table("MainPower").as_ref().is_some_and(has_yan)
                || record.list("SubPower").is_some_and(|powers| {
                    powers.records()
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
    random_seed: u64,
    reward_seed: u64,
) -> RuleResult<Option<Value>> {
    let (family, id) = some_or!(selector(choice), return Ok(None));
    if let Some((flower, minimum)) = held_suit_limit(detail, choice) {
        RuleError::reject_if(!holds_suit(pkg, current, flower, minimum)?, "持有的通宝币制不满足检定条件")?;
    }
    let module = document(pkg, "Copper").or_internal("通宝内容缺失")?;
    let coins = records(&module, "CopperData");
    let bag = current["module"]["copper"]["bag"]
        .as_object().filter(|bag| !bag.is_empty()).or_bad_request("钱盒里没有通宝")?;
    let indexes: Vec<_> = bag.iter()
        .filter(|(_, coin)| drawable(detail, coin))
        .map(|(index, _)| index.clone())
        .collect();
    RuleError::reject_if(indexes.is_empty(), "钱盒里没有可以投出的通宝")?;
    if family == "chest" {
        let held = coin_counts(pkg, &coins, bag, &indexes)?;
        RuleError::reject_if((id == 4 && held.flower == 0) || (id == 5 && held.hazard == 0), "钱盒里没有检定要求的币制")?;
    }
    let copper = pick_n(random_seed, &indexes, draw_count(&module, current)?);
    let counts = coin_counts(pkg, &coins, bag, &copper)?;
    let mut outcome = Outcome {
        scene: next_scene.into(),
        reward_seed: Some(reward_seed),
        ..Default::default()
    };
    let number = result(&counts, family, id, &mut outcome);
    let divine_event_id = format!("rogue_5_copperEve_{number}");
    check_native_result(pkg, &module, &divine_event_id, family, id, &mut outcome)?;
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
        for id in rogue_5_mechanics::pick_relics(state, detail, current, outcome.rare, random_seed ^ 1, outcome.relics)? {
            outcome.item(&id, 1);
        }
    }
    if outcome.scene.is_empty() {
        outcome.scene = scene["id"].as_str().or_internal("投钱检定场景缺失")?.to_owned();
    }
    super::agent::record_draw(pkg, state, choice)?;
    let result = CopperDraw {
        hit_reason: copper.iter().map(|id| (id.clone(), 0)).collect(),
        copper,
        divine_event_id,
        exchange_info: Vec::new(),
    };
    let event = draw_event(state, &result)?;
    let index = event["index"].as_str().or_internal("投钱检定编号缺失")?;
    crate::ext::ext_set(state, &[PATH, &[index]].concat(), json!(outcome))?;
    Ok(Some(event))
}

pub(super) fn pending(state: &mut PlayerState, event: &Value) -> bool {
    event["index"]
        .as_str()
        .is_some_and(|index| crate::ext::ext_get(state, &[PATH, &[index]].concat()).is_some())
}

pub(in crate::rlv2) fn next_scene(choice: &str, draw: u64) -> Option<&'static str> {
    let succeeds = rng_chance(&mut SeededRng::new(draw), 0.5);
    Some(match choice {
        "choice_ro5_chest_3" if succeeds => "scene_ro5_chest_2",
        "choice_ro5_chest_3" => "scene_ro5_chest_3",
        "choice_ro5_ent3_7" if succeeds => "scene_ro5_ent3_9",
        "choice_ro5_ent3_19" if succeeds => "scene_ro5_ent3_14",
        "choice_ro5_ent3_31" if succeeds => "scene_ro5_ent3_23",
        "choice_ro5_ent3_7" | "choice_ro5_ent3_19" | "choice_ro5_ent3_31" => "scene_ro5_ent3_7",
        _ => return None,
    })
}

fn grant(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    item: &str,
    count: i64,
    now: i64,
) -> RuleResult {
    if item == "rogue_5_sky_ap" {
        super::super::super::portal::change_sky_ap(current, player, count)?;
    } else {
        RunRewards::new(pkg, THEME, detail, now).give(state, player, current, &item, count)?;
    }
    Ok(())
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    event: &Value,
    now: i64,
) -> RuleResult<bool> {
    let index = some_or!(event["index"].as_str(), return Ok(false));
    let path = &[PATH, &[index]].concat();
    let outcome = some_or!(crate::ext::ext_get(state, path), return Ok(false));
    let outcome: Outcome =
        serde_json::from_value(outcome).map_err(|_| RuleError::internal("投钱检定状态无效"))?;
    let detail = pkg.rogue_detail(THEME).or_internal("界园内容缺失")?;
    let mut player = current["player"].take();
    let existing = player["pending"].as_array().map_or(0, Vec::len);
    let reward_seed = match outcome.reward_seed {
        Some(seed) => seed,
        None => {
            // An old unresolved draw had no reward seed. Keep its saved outcome;
            // if an unpublished coin/ticket still needs choosing, bind it to this
            // visit and the accepted scene, never the confirmation time/event number.
            let visit = exploration::cursor_visit_key(&player).unwrap_or_else(||"opening".into());
            random::RunRandom::load(state)?.derive(random::RngDomain::Reward,&[THEME,&visit,"pending-divine",&outcome.scene])
        }
    };
    for (id, count) in outcome.items {
        grant(state, pkg, &detail, current, &mut player, &id, count, now)?;
    }
    if outcome.coins > 0 {
        let module = document(pkg, "Copper").or_internal("通宝内容缺失")?;
        let coins = records(&module, "CopperData");
        let mut rng = SeededRng::new(seed(reward_seed as i64,THEME,"divine-coins"));
        for _ in 0..outcome.coins {
            let id = random_coin(pkg, &coins, "", "", &mut rng).or_internal("投钱检定的随机通宝内容缺失")?;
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
        reward_seed,
        outcome.tickets,
    )?;
    let options = if outcome.options.is_empty() {
        vec!["choice_leave".into()]
    } else {
        outcome.options
    };
    let mut choices = BTreeMap::new();
    let mut additional = BTreeMap::new();
    for id in options {
        let enabled = scene_choice_available_id(current, &player, &detail, &id);
        choices.insert(id.clone(), i64::from(enabled));
        additional.insert(id, json!({"rewards":[]}));
    }
    let scene = json!({
        "id":outcome.scene, "choices":choices, "choiceAdditional":additional, "independent":false
    });
    let seq = next_event_index(state)?;
    let pending = player["pending"].as_array_mut().or_internal("界园事件队列缺失")?;
    let index = pending.len().saturating_sub(existing);
    pending.insert(
        index,
        pending_event(EventKind::Scene, seq, json!({"scene":scene})),
    );
    current["player"] = player;
    crate::ext::ext_remove(state, path)?;
    Ok(true)
}

fn grant_ticket(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
    reward: u64,
    professions: usize,
) -> RuleResult {
    if professions == 0 {
        return Ok(());
    }
    let suffixes: &[&str] = if professions >= 2 {
        &["double_2", "double_3"]
    } else {
        &["pioneer", "warrior", "tank", "sniper", "caster", "support", "medic", "special"]
    };
    let suffix = suffixes[rng_below(&mut SeededRng::new(seed(reward as i64,THEME,"divine-ticket")), suffixes.len())];
    let id = format!("rogue_5_recruit_ticket_{suffix}");
    grant(state, pkg, detail, current, player, &id, 1, now)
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
    let (family, id) = some_or!(choice.strip_prefix("choice_ro5_").and_then(|s| s.rsplit_once('_')), return false);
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
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    choice: &str,
    now: i64,
    reward: u64,
    pushes: &mut Vec<Value>,
) -> RuleResult<bool> {
    RuleError::reject_if(choice == "choice_ro5_lokk56_2" && !qualifies_for_yan_gate(pkg, current), "需要招募至少四名炎国阵营干员")?;
    if let Some(row) = detail.dict_record("Choices", choice) {
        let alias = row.table("DisplayData").and_then(|data| data.nonempty_str("ItemId"));
        let text = row.str("Description").unwrap_or_default();
        if let Some(alias) = alias.filter(|_| text.ends_with("获得并替换通宝")) {
            use crate::rlv2::economy::{ResourceQuote, SpendKind};
            let module = document(pkg, "Copper").or_bad_request("原包缺少通宝置换目录")?;
            RuleError::reject_if(copper_replacement(&module, alias).is_none(), "原包缺少选项指定的通宝置换映射")?;
            let gold = player["property"]["gold"].i64_or_zero().max(0);
            let cost = match text {
                "获得并替换通宝" => 0,
                "失去<@ro5.lose>所有</>源石锭，获得并替换通宝" => gold,
                "失去<@ro5.lose>一半</>源石锭，获得并替换通宝" => gold / 2 + gold % 2,
                _ => return Err(RuleError::bad_request("原包通宝置换的成本语义不明；未扣除资产")),
            };
            ResourceQuote::single(SpendKind::Gold, cost)?.pay_parts(player, current)?;
            if cost > 0 {
                run_counter_add(state, &["goldSpent"], cost);
            }
            offer_coin(state, pkg, current, player, alias, now)?;
            return Ok(true);
        }
    }
    let mut rng = SeededRng::new(reward);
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
        if matches!(choice, "choice_ro5_lokk56_4" | "choice_ro5_lokk56_12" | "choice_ro5_lokk56_13") {
            let phase = difficulty_effects::current(pkg,current).count("wrath.phase");
            let wrath_data = document(pkg, "Wrath").or_bad_request("当前内容缺少岁时")?;
            let hidden = wrath_data.table("ModuleConsts").and_then(|row|row.nonempty_str("HiddenWrathType"))
                .or_bad_request("当前内容缺少隐藏岁时类型")?;
            let mut rows = dtnext_data::record::key_values(wrath_data.list("WrathData"))
                .filter(|(_,row)|row.str("Group")==Some(hidden) && row.i64("Level")==Some(phase)
                    && row.bool("IsPacified")!=Some(true));
            let (wrath,_) = rows.next().or_bad_request("当前内容缺少本档隐藏岁时")?;
            if rows.next().is_some() {return Err(RuleError::bad_request("当前内容不能唯一确定隐藏岁时"));}
            gain_wrath(state, pkg, current, wrath)?;
        }
        for id in rogue_5_mechanics::pick_relics(state, detail, current, false, rng.next_f64().to_bits(), relics)? {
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
                    let gold = player["property"]["gold"].i64_or_zero();
                    grant(state, pkg, detail, current, player, GOLD, -gold, now)?;
                    "pool_reroll_copper_high"
                }
                "choice_ro5_spband_35" | "choice_ro5_spband1_29" => {
                    let before = player["property"]["hp"]["current"].i64_or_zero();
                    grant(state, pkg, detail, current, player, "rogue_5_hp", -5, now)?;
                    let paid = before.saturating_sub(player["property"]["hp"]["current"].i64_or_zero());
                    rogue_5_combat::record_hp_cost(pkg, current, paid);
                    "pool_reroll_copper_low"
                }
                _ => "",
            };
            let gained = super::agent::reroll_coins(state, pkg, current, player, pool, &mut rng, now)?;
            pushes.extend(gained.into_iter().map(|id| crate::rlv2::push::message(
                "rlv2GotRandCopper", json!({"id": id}),
            )));
        }
        "choice_ro5_spband_2" | "choice_ro5_spband1_2" => {
            grant_ticket(state, pkg, detail, current, player, now, reward, 1)?;
        }
        "choice_ro5_spband_49" | "choice_ro5_spband1_37" => {
            for id in rogue_5_mechanics::pick_relics(state, detail, current, false, rng.next_f64().to_bits(), 3)? {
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
        "choice_ro5_ticket_1" | "choice_ro5_spband_10" | "choice_ro5_spband1_9" => {
            let max = detail.table("GameConst").and_then(|row| row.i64("RecruitStashMaxNum"))
                .filter(|&max| max > 0).or_bad_request("原包缺少留存招募券上限")?;
            let inventory = &mut current["inventory"];
            let limit = inventory["stashRecruitLimit"].i64_or_zero();
            inventory["stashRecruitLimit"] = json!(limit.saturating_add(1).min(max));
            grant_ticket(state, pkg, detail, current, player, now, reward, 1)?;
        }
        "choice_ro5_ticket_4"
        | "choice_ro5_spband_13"
        | "choice_ro5_spband1_12"
        | "choice_ro5_ticket_6" => {
            let max = detail.table("GameConst").and_then(|row| row.i64("RecruitStashMaxNum"))
                .filter(|&max| max > 0).or_bad_request("原包缺少留存招募券上限")?;
            let inventory = &mut current["inventory"];
            let cap = inventory["stashRecruitLimit"].i64_or_zero().clamp(0, max) as usize;
            let stash = inventory["stashRecruit"].as_array_mut().or_internal("界园暂存招募券状态缺失")?;
            let count = if choice == "choice_ro5_ticket_6" {
                let count = stash.len();
                stash.clear();
                count
            } else {
                cap.saturating_sub(stash.len())
            };
            let pool: Vec<_> = records(detail, "StashableTickets")
                .into_values()
                .filter_map(|entry| entry.str("StashedTicketId"))
                .filter(|id| !id.is_empty())
                .collect();
            RuleError::internal_if(count > 0 && pool.is_empty(), "界园缺少可暂存的招募券配置")?;
            stash.extend((0..count).map(|_| json!(pool[rng_below(&mut rng, pool.len())])));
        }
        "choice_ro5_ticket_8" | "choice_ro5_spband_16" | "choice_ro5_spband1_15" => {
            grant(state, pkg, detail, current, player, GOLD, 4, now)?;
            grant_ticket(state, pkg, detail, current, player, now, reward, 1)?;
        }
        "choice_ro5_heaven5_8" => {
            grant(state, pkg, detail, current, player, GOLD, 10, now)?;
            grant(state, pkg, detail, current, player, TICKET, 1, now)?;
        }
        "choice_ro5_heaven3_6" | "choice_ro5_heaven3_7" => {
            let cost = player["property"]["gold"].i64_or_zero().clamp(0, 5);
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
            let slots: Vec<_> = current["inventory"]["relic"].object_entries()
                .filter_map(|(slot, item)| {
                    let id = item["id"].as_str()?;
                    (catalog.get(id)?.i64("Type") == Some(9)
                        && !id.starts_with("rogue_5_relic_final_"))
                    .then(|| slot.clone())
                })
                .collect();
            let replacements = rogue_5_mechanics::pick_relics(
                state, detail, current, false, rng.next_f64().to_bits(), slots.len(),
            )?;
            RuleError::reject_if(replacements.len() != slots.len(), "批量交换没有足够可用的收藏品")?;
            for (slot, replacement) in slots.into_iter().zip(replacements) {
                current["inventory"]["relic"].as_object_mut().or_internal("界园收藏品状态缺失")?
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
            let (hp, shield) = detail.dict_record("Choices", choice)
                .and_then(|row| row.nonempty_str("Description"))
                .and_then(shield_trade).or_bad_request("原包无法确认生命上限与护盾交换")?;
            ResourceQuote::single(SpendKind::HpMax { clamp: true }, hp)?.pay_parts(player, current)?;
            grant(state, pkg, detail, current, player, "rogue_5_shield", shield, now)?;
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
