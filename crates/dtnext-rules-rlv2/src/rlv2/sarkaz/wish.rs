use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use super::super::*;

pub(super) const BELL: &str = "rogue_4_relic_explore_5";
const YEARNING: &str = "rogue_4_relic_explore_6";
const BUY_ALL: &str = "choice_ro4_chest2_10";
const IDEA_COST: i64 = 3;
const KING: [&str; 4] = [
    "rogue_4_relic_legacy_150",
    "rogue_4_relic_legacy_154",
    "rogue_4_relic_fight_7",
    "rogue_4_relic_fight_8",
];
const LORD: [&str; 3] = [
    "rogue_4_relic_fight_14",
    "rogue_4_relic_fight_15",
    "rogue_4_relic_fight_28",
];
const HANDS: [&str; 8] = [
    "rogue_4_relic_hand_6",
    "rogue_4_relic_hand_4",
    "rogue_4_relic_hand_5",
    "rogue_4_relic_hand_7",
    "rogue_4_relic_hand_3",
    "rogue_4_relic_legacy_165",
    "rogue_4_relic_hand_1",
    "rogue_4_relic_hand_2",
];
const BOOKS: [(&str, &str); 2] = [
    ("rogue_4_relic_hand_4", "rogue_4_relic_book_4"),
    ("rogue_4_relic_hand_5", "rogue_4_relic_book_5"),
];

fn held(current: &Value, id: &str) -> bool {
    current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flat_map(|items| items.values())
        .any(|item| item["id"].as_str() == Some(id) && item["used"].as_bool() != Some(true))
}

fn subprofessions<'a>(pkg: &'a Package, current: &Value) -> Vec<(&'a str, i64)> {
    current["troop"]["chars"]
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.values())
        .filter_map(|character| {
            let id = character["currentTmpl"]
                .as_str()
                .filter(|id| !id.is_empty())
                .or_else(|| character["tmplId"].as_str().filter(|id| !id.is_empty()));
            let table = |id| pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id);
            let data = id
                .and_then(table)
                .or_else(|| table(character["charId"].as_str()?))?;
            Some((data.str("SubProfessionId")?, data.i64("Rarity")?))
        })
        .collect()
}

fn suited(pkg: &Package, id: &str, roster: &[(&str, i64)], rarity: i64) -> bool {
    relic_buffs(pkg, super::super::sarkaz_mechanics::THEME, id)
        .into_iter()
        .flatten()
        .filter_map(|buff| buff.text("selector.sub_profession"))
        .any(|selectors| {
            selectors.split('|').any(|selector| {
                roster
                    .iter()
                    .any(|&(profession, rank)| rank >= rarity && selector == profession)
            })
        })
}

fn specific_reward(pkg: &Package, current: &Value, player: &Value) -> Option<&'static str> {
    let roster = subprofessions(pkg, current);
    if let Some(id) = HANDS
        .into_iter()
        .find(|id| !held(current, id) && suited(pkg, id, &roster, 5))
    {
        return Some(id);
    }
    if let Some((_, book)) = BOOKS.into_iter().find(|(hand, book)| {
        held(current, hand) && !held(current, book) && suited(pkg, hand, &roster, 4)
    }) {
        return Some(book);
    }
    let gold = player["property"]["gold"].as_i64().unwrap_or(0);
    for (amount, id) in [
        (150, "rogue_4_relic_legacy_146"),
        (80, "rogue_4_relic_legacy_174"),
    ] {
        if gold >= amount && !held(current, id) {
            return Some(id);
        }
    }
    let hp = player["property"]["hp"]["current"].as_i64().unwrap_or(0);
    if hp == 1 {
        if let Some(id) = KING.into_iter().find(|id| !held(current, id)) {
            return Some(id);
        }
    }
    if held(current, "rogue_4_relic_fight_27")
        && hp > 0
        && player["property"]["hp"]["max"].as_i64() == Some(hp)
    {
        return LORD.into_iter().find(|id| !held(current, id));
    }
    None
}

fn available_ideas(current: &Value) -> usize {
    current["module"]["fragment"]["fragments"]
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.values())
        .filter(|item| {
            item["id"].as_str() == Some(super::super::sarkaz_mechanics::IDEA) && item["used"].as_bool() != Some(true)
        })
        .count()
}

fn reward(id: &str) -> Value {
    json!({"id":id,"count":1,"type":"ITEM"})
}

fn random_reward(
    pkg: &Package,
    current: &Value,
    rng: &mut SeededRng,
    offered: &std::collections::BTreeSet<String>,
) -> Result<Option<Value>, RuleError> {
    let start = rng_below(rng, 3);
    for n in 0..3 {
        let rarity = 2 + ((start + n) % 3) as i64;
        let candidates =
            super::super::sarkaz_mechanics::reward_candidates(pkg, current, rarity, offered.len() + 1, rng)?;
        if let Some(id) = candidates
            .iter()
            .filter_map(|item| item["id"].as_str())
            .find(|id| !offered.contains(*id))
        {
            return Ok(Some(reward(id)));
        }
    }
    Ok(None)
}

pub(in crate::rlv2) fn configure(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    scene: &mut Value,
    now: i64,
    event: i64,
) -> Result<(), RuleError> {
    if !matches!(
        scene["id"].as_str(),
        Some("scene_ro4_chest_enter" | "scene_ro4_chest2_enter")
    ) {
        return Ok(());
    }
    let yearning = held(current, YEARNING);
    let (scene_id, family) = if yearning {
        ("scene_ro4_chest2_enter", "choice_ro4_chest2_")
    } else {
        ("scene_ro4_chest_enter", "choice_ro4_chest_")
    };
    let exists = |choice: &str| scrap::row(detail, "Choices", choice).is_some();
    let mut choices = Map::new();
    let mut extra = Map::new();
    let mut all = Vec::new();
    let mut offered = std::collections::BTreeSet::new();
    let mut rng = SeededRng::new(seed(now, super::super::sarkaz_mechanics::THEME, &format!("wish|{event}")));

    let specific = yearning
        .then(|| specific_reward(pkg, current, player))
        .flatten();
    if let Some(id) = specific {
        offered.insert(id.to_owned());
    }
    let mut numbers = vec![1, 2];
    if held(current, BELL) {
        numbers.push(3);
    }
    if super::super::sarkaz_relics::extra_relic_options(pkg, current) > 0 {
        numbers.push(4);
    }
    if yearning {
        // 具体条件的多个包内选项使用相同文本和结果场景。统一使用有完整后继的选项 5。
        numbers.push(if specific.is_some() { 5 } else { 6 });
    }

    for number in numbers {
        let choice = format!("{family}{number}");
        if !exists(&choice) {
            continue;
        }
        let item = if number == 5 {
            specific.map(reward)
        } else {
            random_reward(pkg, current, &mut rng, &offered)?
        };
        let Some(item) = item else { continue };
        if let Some(id) = item["id"].as_str() {
            offered.insert(id.into());
        }
        choices.insert(choice.clone(), json!(1));
        extra.insert(choice, json!({"rewards":[item.clone()]}));
        all.push(item);
    }
    if yearning && all.len() > 1 && exists(BUY_ALL) {
        choices.insert(
            BUY_ALL.into(),
            json!(i64::from(available_ideas(current) >= IDEA_COST as usize)),
        );
        extra.insert(BUY_ALL.into(), json!({"rewards":all}));
    }
    if choices.is_empty() {
        let leave = format!("{family}1");
        if exists(&leave) {
            choices.insert(leave.clone(), json!(1));
            extra.insert(leave, json!({"rewards":[]}));
        }
    }
    scene["id"] = json!(scene_id);
    scene["choices"] = Value::Object(choices);
    scene["choiceAdditional"] = Value::Object(extra);
    Ok(())
}

pub(in crate::rlv2) fn is_all(choice: &str) -> bool {
    choice == BUY_ALL
}
