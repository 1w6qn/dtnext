use dtnext_rules_core::prelude::*;
use super::super::*;
use crate::ext::{ext_get, ext_get_i64, ext_remove, ext_set, ext_set_i64};

const THEME: &str = "rogue_2";
const EXCHANGE: &[&str] = &["rlv2", "run", "caerulaExchange"];
const DISPATCH: &[&str] = &["rlv2", "run", "caerulaDispatch"];
const EXCHANGE_CHOICE: &str = "choice_ro2_sacrifice_1";
const DISPATCH_CHOICE: &str = "choice_ro2_expedition_1";

pub(in crate::rlv2) fn royal_choice(choice: &str) -> bool {
    matches!(choice, "choice_ro2_king_1" | "choice_ro2_king_3")
}

fn royal_relic(pkg: &Package, id: &str) -> bool {
    relic_buffs(pkg, THEME, id).into_iter().flatten().any(|buff| {
        buff.key == "global_buff_normal"
            && buff.text("key").as_deref() == Some("rogue_2_relic_mark[king_suit]")
    })
}

pub(in crate::rlv2) fn royal_roll(
    state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value,
    choice: &str, event: &str, result: &mut Value, preview: &[Value],
    advertised_next: &str, config: Option<&RunPoolConfig>,
) -> RuleResult<String> {
    let dice = pkg.rogue_module(THEME).and_then(|module| module.table("Dice"))
        .or_bad_request("原包缺少诸王不再的骰子资料")?;
    let group = dice.records("DiceChoices")
        .find(|row| row.str("Key") == Some(choice)).and_then(|row| row.str("Value"))
        .or_bad_request("原包缺少诸王不再的骰组")?;
    RuleError::reject_if(result["diceRuleGroupId"].as_str() != Some(group), "诸王不再的骰组不符")?;
    let outcome = dice.dict_record("DiceEvents", result["diceEventId"].as_str().unwrap_or_default())
        .filter(|row| row.str("DiceGroupId") == Some(group) && row.str("DiceEndingScene") == Some("诸王不再"))
        .or_bad_request("原包缺少诸王不再的骰点结果")?;
    match outcome.enum_name("DiceResultClass", "enum__Torappu_DiceResultClass") {
        Some("BAD") => {
            // An unsuccessful roll returns to the search, not the final
            // walk-away. The authored leave choice alone links to that ending.
            let scene = detail.dict_record("ChoiceScenes", "scene_ro2_king_1")
                .filter(|row| row.str("Title") == Some("诸王不再")
                    && row.nonempty_str("Description").is_some_and(|copy| {
                        copy.starts_with("你并没有看到特别值得获取的财宝")
                    }))
                .or_bad_request("原包缺少诸王不再的继续搜索场景")?;
            Ok(scene.nonempty_str("Id")
                .filter(|id| *id == "scene_ro2_king_1")
                .or_bad_request("诸王不再的继续搜索场景编号不符")?.to_owned())
        }
        Some("GOOD") => {
            let scene = detail.dict_record("ChoiceScenes", advertised_next)
                .filter(|row| row.str("Title") == Some("诸王不再"))
                .or_bad_request("原包缺少诸王不再的成功场景")?;
            let next = scene.str("Id").filter(|id| *id == advertised_next)
                .or_bad_request("诸王不再的成功场景编号不符")?;
            let mut royal = super::super::rogue_2_archive::pool(state, pkg, detail, current, "relic");
            let config = config.filter(|_| pkg.allows_custom_rlv2_rules());
            royal.retain(|id| royal_relic(pkg, id)
                && config.and_then(|cfg| cfg.weight(PoolKind::ItemRelic, id)) != Some(0));
            let persisted = match preview {
                [item] if item["count"].as_i64() == Some(1) => item["id"].as_str()
                    .filter(|id| royal.iter().any(|entry| entry == id)).map(str::to_owned),
                _ => None,
            };
            let reward = persisted.or_else(|| pick_pool_n(
                random::keyed(state, current, "caerula-king", event),
                &royal, 1, config, PoolKind::ItemRelic,
            ).pop());
            if let Some(id) = reward {
                result["reward"] = json!([{"id":id,"count":1}]);
            }
            Ok(next.to_owned())
        }
        _ => Err(RuleError::bad_request("原包诸王不再的骰点类别不明确")),
    }
}

pub(in crate::rlv2) fn encounter_relic(
    state: &mut PlayerState, current: &Value, choice: &str, event: &str,
) -> Option<&'static str> {
    if choice != "choice_ro2_1_1" {
        return None;
    }
    let mut rng = SeededRng::new(random::keyed(state, current, "tidewatcher", event));
    Some(["rogue_2_relic_fight_38", "rogue_2_relic_fight_39"][rng_below(&mut rng, 2)])
}

pub(in crate::rlv2) fn project_terminal(
    state: &mut PlayerState,
    current: &Value,
    scene: &mut Value,
    event: &str,
) {
    if scene["id"].as_str() != Some("scene_ro2_6_1") {
        return;
    }
    let cleared = super::super::rogue_2_archive::has_cleared(state, current);
    let mut rng = SeededRng::new(random::keyed(state, current, "caerula-terminal", event));
    let hidden = ["choice_ro2_6_2", "choice_ro2_6_3", "choice_ro2_6_4", "choice_ro2_6_5"]
        [rng_below(&mut rng, 4)];
    for branch in ["choices", "choiceAdditional"] {
        if let Some(options) = scene[branch].as_object_mut() {
            options.retain(|id, _| if cleared { id != hidden } else { id == "choice_ro2_6_5" });
        }
    }
}

const STORY_DICE: &[&str] = &["rlv2", "run", "authoredStoryDice"];

pub(in crate::rlv2) fn is_story_dice_choice(choice: &str) -> bool {
    choice == "choice_ro2_liar1_1" || choice.strip_prefix("choice_ro2_9_")
        .and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| n == 1 || (3..=12).contains(&n))
}

pub(in crate::rlv2) fn story_dice_route(
    state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, choice: &str,
    index: &str, result: &mut Value,
) -> RuleResult<Option<String>> {
    if !is_story_dice_choice(choice) { return Ok(None); }
    let doctor = choice == "choice_ro2_liar1_1";
    let title = if doctor { "医者之志" } else { "信念" };
    let dice = pkg.rogue_module(THEME).and_then(|module| module.table("Dice"))
        .or_bad_request("原包缺少本次场景骰规则")?;
    let group = dice.records("DiceChoices").find(|rule| rule.str("Key") == Some(choice))
        .and_then(|rule| rule.nonempty_str("Value")).or_bad_request("原包缺少本次场景骰组")?;
    RuleError::reject_if(result["diceRuleGroupId"].as_str() != Some(group), "场景骰组不符")?;
    let id = result["diceEventId"].as_str().or_bad_request("场景缺少骰子结果")?.to_owned();
    let rule = dice.dict_record("DiceEvents", &id)
        .filter(|rule| rule.str("DiceGroupId") == Some(group) && rule.str("DiceEndingScene") == Some(title))
        .or_bad_request("原包没有对应的场景骰结果")?;
    let good = match rule.enum_name("DiceResultClass", "enum__Torappu_DiceResultClass") {
        Some("GOOD") => true,
        Some("BAD" | "NORMAL") => false,
        _ => return Err(RuleError::bad_request("原包场景骰结果无法辨识")),
    };
    let next = if doctor {
        let book = "rogue_2_relic_grace_60";
        RuleError::reject_if(detail.dict_record("Items", book).and_then(|item| item.str("Name")) != Some("便携经书"),
            "原包缺少医者之志的固定经书奖励")?;
        result["reward"] = json!([{"id":book,"count":1}]);
        // Both results describe separate rewards. The shared follow-up copy
        // is intentional; it does not make their random pools interchangeable.
        "scene_ro2_liar1_1"
    } else if good {
        "scene_ro2_9_3"
    } else if choice == "choice_ro2_9_1" {
        "scene_ro2_9_1"
    } else {
        "scene_ro2_9_4"
    };
    scene_options(crate::rlv2::catalog::loaded(pkg)?.menus(), detail, next).or_bad_request("原包缺少该场景骰的后续阶段")?;
    if doctor || good {
        // The native row identifies this result, but not the reward candidates
        // and weights. Never substitute an ordinary archive roll for it.
        let mut path = STORY_DICE.to_vec();
        path.push(index);
        ext_set(state, &path, json!({"choice":choice,"diceEventId":id,"reward":"unresolved","confirmed":false}))?;
    }
    Ok(Some(next.into()))
}

pub(in crate::rlv2) fn confirm_story_dice(state: &mut PlayerState, index: &str, result: &Value) -> RuleResult {
    let mut path = STORY_DICE.to_vec();
    path.push(index);
    if let Some(mut record) = ext_get(state, &path) {
        if record["diceEventId"].as_str() == result["diceEventId"].as_str() {
            record["confirmed"] = json!(true);
            ext_set(state, &path, record)?;
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn feeding_branch(
    menus: crate::rlv2::catalog::SceneMenus<'_>,
    detail: &Record<'_>, scene: &Value, row: &scene::ChoiceRow, roll: u64,
) -> RuleResult<Option<String>> {
    if row.id != "choice_ro2_8_3" { return Ok(None); }
    RuleError::reject_if(row.ty != 3 || scene["id"] != "scene_ro2_8_2", "当前不在设身处地的继续喂食阶段")?;
    let chance: usize = row.description.strip_prefix("消耗<@ro2.lose>2</>目标生命，只有<@ro2.lose>")
        .and_then(|copy| copy.strip_suffix("%</>概率喂食成功"))
        .and_then(|text| text.parse().ok()).filter(|n| (1..=100).contains(n))
        .or_bad_request("原包缺少继续喂食的概率")?;
    let mut rng = SeededRng::new(roll);
    let next = if rng_below(&mut rng, 100) < chance { "scene_ro2_8_1" } else { "scene_ro2_8_4" };
    scene_options(menus, detail, next).or_bad_request("原包缺少喂食所需续幕")?;
    Ok(Some(next.into()))
}

const SAFE_HOUSE_TITLE: &str = "安全屋";
const SAFE_HOUSE_EXTRA: &str = "活用安全屋";
const SAFE_HOUSE_REWARD_SCENE: &str = "scene_ro2_rest_7";

fn safe_house_scene_number(scene: &str) -> Option<u8> {
    scene.strip_prefix("scene_ro2_rest_")?.parse().ok()
}

fn safe_house_reuse_row(detail: &Record<'_>, choice: &str) -> bool {
    matches!(choice, "choice_ro2_rest_7" | "choice_ro2_rest_8" | "choice_ro2_rest_15")
        && detail.dict_record("Choices", choice).is_some_and(|row| {
            row.i64("Type") == Some(2) && row.str("Title") == Some(SAFE_HOUSE_EXTRA)
                && row.str("NextSceneId") == Some(SAFE_HOUSE_REWARD_SCENE)
        })
}

fn safe_house_can_reuse(detail: &Record<'_>, current: &Value) -> bool {
    current["inventory"]["relic"].object_values().any(|band| {
        band["used"].as_bool() != Some(true) && band["id"].as_str().is_some_and(|id| {
            matches!(id, "rogue_2_band_20" | "rogue_2_band_21" | "rogue_2_band_22")
                && detail.dict_record("Items", id).and_then(|row| row.nonempty_str("Usage"))
                    .is_some_and(|text| text.contains("在“安全的角落”节点可额外选择一次奖励"))
        })
    })
}

fn safe_house_reward(detail: &Record<'_>, n: u8) -> Option<(String, i64)> {
    let (i, target) = match n {
        1..=6 => (n, n),
        9..=14 => (n - 8, n - 1),
        _ => return None,
    };
    let (expected, count) = match i {
        1 => ("rogue_2_hpmax", 3),
        2 => ("rogue_2_upgrade_ticket_all", 1),
        3 => ("rogue_2_population", 3),
        4 => ("rogue_2_squad_capacity", 1),
        5 => ("rogue_2_dice", 2),
        6 => ("rogue_2_san", 15),
        _ => return None,
    };
    let row = detail.dict_record("Choices", &format!("choice_ro2_rest_{n}"))?;
    let target = format!("scene_ro2_rest_{target}");
    let id = row.table("DisplayData")?.nonempty_str("ItemId")?;
    let description = row.nonempty_str("Description")?;
    let amount = if i == 2 && description == "获得进阶券"
        && detail.dict_record("UpgradeTickets", id).is_some() {
        1
    } else {
        description.split_once("<@ro2.get>")?.1.split_once("</>")?.0.parse().ok()?
    };
    (row.i64("Type") == Some(4) && row.str("NextSceneId") == Some(target.as_str())
        && detail.dict_record("ChoiceScenes", &target)?.str("Title") == Some(SAFE_HOUSE_TITLE)
        && id == expected && amount == count && detail.dict_record("Items", id).is_some())
        .then(|| (id.to_owned(), amount))
}

fn safe_house_scene_options(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    if detail.dict_record("ChoiceScenes", scene)?.str("Title") != Some(SAFE_HOUSE_TITLE) {
        return None;
    }
    if scene == "scene_ro2_rest_enter" || scene == SAFE_HOUSE_REWARD_SCENE {
        let range = if scene == "scene_ro2_rest_enter" { 1..=6 } else { 9..=14 };
        return range.map(|n| safe_house_reward(detail, n).map(|_| format!("choice_ro2_rest_{n}"))).collect();
    }
    matches!(safe_house_scene_number(scene), Some(1..=6 | 8..=13))
        .then(|| vec!["choice_leave".into()])
}

pub(in crate::rlv2) fn safe_house_followup(
    detail: &Record<'_>, current: &Value, scene: &mut Value,
) {
    if !safe_house_can_reuse(detail, current) { return; }
    let Some(scene_id) = scene["id"].as_str() else { return };
    if !matches!(safe_house_scene_number(scene_id), Some(1..=6))
        || detail.dict_record("ChoiceScenes", scene_id).and_then(|row| row.str("Title")) != Some(SAFE_HOUSE_TITLE)
        || !safe_house_reuse_row(detail, "choice_ro2_rest_7")
    {
        return;
    }
    // Three identical authored continuations share this destination, but
    // the table does not associate any alias with a particular squad.
    if scene["choices"].as_object().is_some_and(|choices| {
        !["choice_ro2_rest_7", "choice_ro2_rest_8", "choice_ro2_rest_15"]
            .into_iter().any(|id| choices.contains_key(id))
    }) {
        scene["choices"]["choice_ro2_rest_7"] = json!(1);
        scene["choiceAdditional"]["choice_ro2_rest_7"] = json!({"rewards":[]});
    }
}

pub(in crate::rlv2) fn repair_safe_house_pending(detail: &Record<'_>, current: &mut Value) {
    if !safe_house_can_reuse(detail, current) { return; }
    let Some(pending) = current["player"]["pending"].as_array() else { return };
    let patches: Vec<_> = pending.iter().enumerate().filter_map(|(index, event)| {
        if event["type"] != "SCENE" { return None; }
        let scene = &event["content"]["scene"];
        if !matches!(safe_house_scene_number(scene["id"].as_str()?), Some(1..=6)) {
            return None;
        }
        let mut updated = scene.clone();
        safe_house_followup(detail, current, &mut updated);
        (updated != *scene).then_some((index, updated))
    }).collect();
    for (index, scene) in patches {
        current["player"]["pending"][index]["content"]["scene"] = scene;
    }
}

pub(in crate::rlv2) fn safe_house_selection(
    detail: &Record<'_>, current: &Value, scene: &str, choice: &str,
) -> RuleResult<Option<Vec<(String, i64)>>> {
    let Some(n) = choice.strip_prefix("choice_ro2_rest_").and_then(|id| id.parse::<u8>().ok()) else {
        return Ok(None);
    };
    RuleError::reject_if(
        detail.dict_record("ChoiceScenes", scene).and_then(|row| row.str("Title")) != Some(SAFE_HOUSE_TITLE),
        "安全屋选项不属于当前待办场景",
    )?;
    if matches!(n, 7 | 8 | 15) {
        RuleError::reject_if(!matches!(safe_house_scene_number(scene), Some(1..=6))
            || !safe_house_can_reuse(detail, current) || !safe_house_reuse_row(detail, choice),
            "当前不能额外使用安全屋")?;
        return Ok(Some(Vec::new()));
    }
    RuleError::reject_if(!match n {
        1..=6 => scene == "scene_ro2_rest_enter",
        9..=14 => scene == SAFE_HOUSE_REWARD_SCENE && safe_house_can_reuse(detail, current),
        _ => false,
    }, "安全屋奖励不属于当前阶段")?;
    let reward = safe_house_reward(detail, n).or_bad_request("原包缺少该项安全屋奖励")?;
    Ok(Some(vec![reward]))
}

pub(in crate::rlv2) fn scene_options(menus: crate::rlv2::catalog::SceneMenus<'_>, detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    if scene.starts_with("scene_ro2_rest_") {
        return safe_house_scene_options(detail, scene);
    }
    let (family, step) = scene.strip_prefix("scene_ro2_")?.rsplit_once('_')?;
    let authored = detail.dict_record("ChoiceScenes", scene)?;
    let established: Option<&[&str]> = match (family, step, authored.str("Title")) {
        ("wish", "enter", Some("消失的习俗")) => {
            // 4–7 是「物尽其用」的额外选项，普通许愿只展示前三条鳞鱼。
            let options = ["choice_ro2_wish_1", "choice_ro2_wish_2", "choice_ro2_wish_3"];
            return options.into_iter().map(|id| {
                let row = detail.dict_record("Choices", id)?;
                (row.str("NextSceneId") == Some("scene_ro2_wish_1")
                    && row.str("Description") == Some("可能获得这件收藏品")).then(|| id.to_owned())
            }).collect();
        }
        ("task", "1" | "2" | "3" | "4", Some("郁金香的委托"))
            if detail.dict_record("Choices", &format!("choice_ro2_task_{step}"))?.str("NextSceneId") == Some(scene) =>
        {
            Some(&["choice_leave"])
        }
        // 委托报酬的额外选择由 continue_reward 按本局分队和事件编号生成。
        ("taskreward1" | "taskreward2" | "taskreward3", "1" | "2" | "3", Some("郁金香的委托")) =>
            Some(&["choice_leave"]),
        ("trade1", "1" | "2" | "3", Some("相逢"))
        | ("trade2", "1" | "2" | "3", Some("远销海外"))
        | ("trade3", "1" | "2", Some("海嗣学者"))
        | ("trade4", "3" | "4", Some("为了生存")) => Some(&["choice_leave"]),
        ("trade4", "enter", Some("为了生存")) => Some(&["choice_ro2_trade4_1", "choice_ro2_trade4_4"]),
        ("trade4", "1", Some("为了生存")) => Some(&["choice_ro2_trade4_2", "choice_ro2_trade4_4"]),
        ("trade4", "2", Some("为了生存")) => Some(&["choice_ro2_trade4_3", "choice_ro2_trade4_4"]),
        ("8", "enter", Some("设身处地")) => Some(&["choice_ro2_8_1", "choice_ro2_8_2"]),
        // These choices have the same authored success destination. A native
        // two-profession offer still needs an actual recorded proposal.
        ("8", "1", Some("设身处地")) => Some(&["choice_ro2_8_4", "choice_ro2_8_5", "choice_ro2_8_6", "choice_ro2_8_7"]),
        ("8", "2", Some("设身处地")) => Some(&["choice_ro2_8_3", "choice_ro2_8_2"]),
        ("8", "3" | "4", Some("设身处地")) => Some(&["choice_ro2_8_8"]),
        ("9", "enter", Some("信念")) => Some(&["choice_ro2_9_1", "choice_ro2_9_2"]),
        // Optional retries have no native selection weights. The authored
        // no-fee retry is distinct from the selected optional menu.
        ("9", "1", Some("信念")) => Some(&["choice_ro2_9_12", "choice_leave"]),
        ("9", "2" | "3" | "4" | "5", Some("信念")) => Some(&["choice_leave"]),
        _ => None,
    };
    if let Some(options) = established {
        return options.iter().all(|id| detail.dict_record("Choices", id).is_some())
            .then(|| options.iter().map(|id| (*id).to_owned()).collect());
    }
    if let Some(options) = menus.get(scene) {
        return Some(options);
    }
    if scene == "scene_ro2_king_enter"
        && detail.dict_record("ChoiceScenes", scene)?.str("Title") == Some("诸王不再")
        && detail.dict_record("Choices", "choice_ro2_king_1")?.str("Description") == Some("可能获得一件国王收藏品")
    {
        // The authored search route is proven by its DiceChoices linkage.
        // Do not expose the separate ordinary random-reward menu without its pool.
        return Some(vec!["choice_ro2_king_1".into(), "choice_leave".into()]);
    }
    if scene == "scene_ro2_king_1"
        && detail.dict_record("ChoiceScenes", scene)?.str("Title") == Some("诸王不再")
        && detail.dict_record("Choices", "choice_ro2_king_3")
            .is_some_and(|row| row.str("Title") == Some("继续寻找诸王的财宝")
                && row.str("NextSceneId") == Some("scene_ro2_king_2"))
        && detail.dict_record("Choices", "choice_ro2_king_4")
            .is_some_and(|row| row.str("Description") == Some("就此离开")
                && row.str("NextSceneId") == Some("scene_ro2_king_3"))
    {
        return Some(vec!["choice_ro2_king_3".into(), "choice_ro2_king_4".into()]);
    }
    let leave = matches!((family, step),
        ("1" | "4" | "5", "1" | "2" | "3")
            | ("6", "6" | "7")
            | ("blood1" | "liar1" | "expedition", "1" | "2")
            | ("san1", "1" | "3")
            | ("exchange", "10")
            | ("king", "2" | "3" | "4")
            | ("wish", "1")
            | ("sacrifice", "4" | "5"));
    leave.then(|| vec!["choice_leave".into()])
}

fn exchange_rarity(detail: &Record<'_>, id: &str) -> Option<i64> {
    let item = detail.dict_record("Items", id)?;
    if item.i64("Type") != Some(9) || item.bool("CanSacrifice") != Some(true) {
        return None;
    }
    if id.starts_with("rogue_2_relic_curse_") {
        return Some(2);
    }
    item.i64("Rarity").filter(|rarity| (2..=4).contains(rarity))
}

pub(in crate::rlv2) fn choice_available(detail: &Record<'_>, current: &Value, choice: &str) -> Option<bool> {
    match choice {
        "choice_ro2_trade2_2" => Some(super::combat::light(current) >= 50),
        "choice_ro2_trade2_3" => Some(super::combat::light(current) < 50),
        "choice_ro2_liar2_1" => Some(has_relic(current, "rogue_2_relic_grace_60")),
        "choice_ro2_liar2_2" => Some(has_relic(current, "rogue_2_relic_grace_81")),
        EXCHANGE_CHOICE => Some(
            current["inventory"]["relic"].object_values()
                .filter_map(|item| item["id"].as_str())
                .any(|id| exchange_rarity(detail, id).is_some()),
        ),
        DISPATCH_CHOICE => Some(
            current["troop"]["expedition"]
                .as_array()
                .is_none_or(Vec::is_empty)
                && current["troop"]["chars"]
                    .as_object()
                    .is_some_and(|chars| !chars.is_empty()),
        ),
        _ => None,
    }
}

pub(in crate::rlv2) fn begin_exchange(
    state: &mut PlayerState,
    origin: &Value,
    player: &Value,
) -> RuleResult<Value> {
    let seq = next_event_index(state)?;
    let index = format!("e_{seq}");
    ext_set(
        state,
        EXCHANGE,
        json!({"index": index, "cursor": player["cursor"], "origin": origin}),
    )?;
    Ok(json!({
        "index": index,
        "type": "SACRIFICE",
        "content": {"sacrifice": {"type": 0, "priceId": "", "cost": 0, "_choiceId": EXCHANGE_CHOICE}}
    }))
}

pub(in crate::rlv2) fn resolve_exchange(
    state: &mut PlayerState,
    pkg: &Package,
    choice: Option<&str>,
    leave: bool,
) -> RuleResult<Vec<Value>> {
    let mut candidate = state.fork();
    let current = candidate.get(&["rlv2", "current"]).or_bad_request("当前没有进行中的探索")?;
    let mut player = current["player"].clone();
    let cursor = player["cursor"].clone();
    let pending = player["pending"]
        .as_array_mut().filter(|rows| !rows.is_empty()).or_bad_request("当前没有待处理的收藏品交换")?;
    let context = ext_get(&mut candidate, EXCHANGE)
        .filter(|context| {
            pending[0]["type"] == "SACRIFICE"
                && pending[0]["index"] == context["index"]
                && cursor == context["cursor"]
        }).or_bad_request("当前没有待处理的收藏品交换")?;
    let next_scene = if leave || choice.is_none_or(str::is_empty) {
        context["origin"].clone()
    } else {
        let inst = choice.unwrap_or_default();
        let detail = pkg.rogue_detail(THEME).or_internal("水月主题配置缺失")?;
        let offered = current["inventory"]["relic"][inst]["id"].str_or_empty();
        let rarity = exchange_rarity(&detail, offered).or_bad_request("该收藏品不可交换")?;
        let pool_config = active_pool_config(&mut candidate, THEME)?;
        let all = super::super::rogue_2_archive::pool(&mut candidate, pkg, &detail, &current, "relic");
        let pool: Vec<_> = all
            .into_iter()
            .filter(|id| {
                !has_relic(&current, id)
                    && !id.starts_with("rogue_2_relic_curse_")
                    && detail.dict_record("Items", id).and_then(|row| row.i64("Rarity"))
                        == Some(rarity)
            })
            .collect();
        let rewards = pick_pool_n(
            random::keyed(&mut candidate, &current, "caerula-exchange", &format!("{}|{inst}", pending[0]["index"])),
            &pool,
            1,
            pool_config.as_ref(),
            PoolKind::ItemRelic,
        );
        let reward = rewards.first().or_bad_request("该稀有度没有可用的交换藏品")?;
        let (scene, option) = match rarity {
            2 => ("scene_ro2_sacrifice_1", "choice_ro2_sacrifice_3"),
            3 => ("scene_ro2_sacrifice_2", "choice_ro2_sacrifice_5"),
            _ => ("scene_ro2_sacrifice_3", "choice_ro2_sacrifice_7"),
        };
        candidate.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", inst])?;
        json!({
            "index": pending[0]["index"],
            "type": "SCENE",
            "content": {"scene": {
                "id": scene,
                "choices": {(option): 1},
                "choiceAdditional": {(option): {"rewards":[{"id":reward,"type":"ITEM","count":1}]}},
                "independent": false
            }}
        })
    };
    ext_remove(&mut candidate, EXCHANGE)?;
    pending[0] = next_scene;
    candidate.save_part("player", player)?;
    *state = candidate;
    Ok(Vec::new())
}

pub(in crate::rlv2) fn dispatch(
    state: &mut PlayerState,
    pkg: &Package,
    mut current: Value,
    choice: Option<&str>,
    leave: bool,
) -> RuleResult {
    let mut player = current["player"].take();
    let zone = player["cursor"]["zone"].as_i64().or_bad_request("缺少紧急运输所在的区域")?;
    let (mut pending, child) = crate::rlv2::runtime::pending::PendingQueue::dispatch(&mut player)?;
    let source = pending.linked_scene(&child)?;
    RuleError::reject_if(child["content"]["expedition"]["_choiceId"] != DISPATCH_CHOICE
        || source["content"]["scene"]["id"] != "scene_ro2_expedition_enter", "没有待处理的紧急运输")?;
    if let Some(id) = choice.filter(|id| !leave && !id.is_empty()) {
        if current["troop"]["chars"].get(id).is_none()
            || current["troop"]["expedition"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
        {
            return Err(RuleError::bad_request("该干员无法派遣或已有干员在外运输"));
        }
        let detail = pkg.rogue_detail(THEME).or_internal("水月主题配置缺失")?;
        source["content"]["scene"] = choice::pinned_scene_content(crate::rlv2::catalog::loaded(pkg)?.menus(),
            &detail,
            &current,
            &player,
            "scene_ro2_expedition_1",
        )?;
        ext_set_i64(state, DISPATCH, zone)?;
        current["troop"]["expedition"] = json!([id]);
        current["troop"]["expeditionDetails"][id] = json!(0);
        state.save_part("troop", current["troop"].take())?;
        run_counter_add(state, &["expeditions"], 1);
    }
    pending.resume(&mut player);
    state.save_part("player", player)?;
    Ok(())
}

fn mutation(id: &str) -> bool {
    id.strip_prefix("rogue_2_mutation_")
        .and_then(|suffix| suffix.parse::<u8>().ok())
        .is_some_and(|n| (1..=18).contains(&n))
}

pub(in crate::rlv2) fn prepare_return(state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &Value) -> bool {
    let source = some_or!(ext_get_i64(state, DISPATCH), return false);
    let zone = some_or!(player["cursor"]["zone"].as_i64(), return false);
    if !(source < zone && zone <= 6 && player["cursor"]["position"].is_null())
        || current["troop"]["hasExpeditionReturn"] == true
    {
        return false;
    }
    let id = some_or!(current.pointer("/troop/expedition/0").and_then(Value::as_str), return false);
    let operator = &current["troop"]["chars"][id];
    let is_upgrade = operator["upgradeLimited"] == true
        && recruit::upgrade_source(state, pkg, operator).is_some_and(|value| value["evolvePhase"] == 2);
    let is_cure = operator["charBuff"]
        .as_array()
        .is_some_and(|buffs| buffs.iter().filter_map(Value::as_str).any(mutation));
    current["troop"]["expeditionReturn"] = json!({
        "char": [{"instId": id, "isUpgrade": is_upgrade, "isCure": is_cure, "isCandle": false}],
        "rewards": [{"id": "rogue_2_population", "count": 2, "instId": id}]
    });
    current["troop"]["hasExpeditionReturn"] = json!(true);
    true
}

pub(in crate::rlv2) fn confirm_return(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> RuleResult {
    let mut current = state.get(&["rlv2", "current"]).or_bad_request("当前没有进行中的探索")?;
    if current["troop"]["hasExpeditionReturn"] != true {
        return Ok(());
    }
    let detail = pkg.rogue_detail(THEME).or_internal("水月主题配置缺失")?;
    let returns = current["troop"]["expeditionReturn"].clone();
    let row = &returns["char"][0];
    let id = row["instId"]
        .as_str()
        .filter(|id| {
            current["troop"]["expedition"][0].as_str() == Some(*id)
                && current["troop"]["chars"].get(*id).is_some()
        }).or_internal("紧急运输归队记录缺少干员")?;
    let mut player = current["player"].clone();
    let operator = &mut current["troop"]["chars"][id];
    if row["isUpgrade"] == true {
        if let Some(source) = recruit::upgrade_source(state, pkg, operator)
            .filter(|ch| ch["evolvePhase"] == 2)
        {
            recruit::project_direct_upgrade(&source, operator);
            run_counter_add(state, &["upgradeChar"], 1);
            run_counter_add(state, &["caerulaUpgrades"], 1);
            // PRTS《水月与深蓝之树》地区委托：归队进阶计入探索统计，但不推进「传授经验」。
        }
    }
    if row["isCure"] == true {
        if let Some(buffs) = operator["charBuff"].as_array_mut() {
            buffs.retain(|buff| buff.as_str().is_none_or(|id| !mutation(id)));
        }
    }
    for reward in returns["rewards"].array_items() {
        RunRewards::new(pkg, THEME, &detail, now).item(state, &mut player, &mut current, reward)?;
    }
    if let Some(details) = current["troop"]["expeditionDetails"].as_object_mut() {
        details.remove(id);
        state.remove_value_with_delta(&[
            "rlv2",
            "current",
            "troop",
            "expeditionDetails",
            id,
        ])?;
    }
    current["troop"]["expedition"] = json!([]);
    current["troop"]["expeditionReturn"] = Value::Null;
    current["troop"]["hasExpeditionReturn"] = json!(false);
    ext_remove(state, DISPATCH)?;
    state.save_part("player", player)?;
    state.save_part("troop", current["troop"].take())?;
    Ok(())
}

pub(in crate::rlv2) fn validate_squad(state: &mut PlayerState, squad: &Value) -> RuleResult {
    if let Some(dispatched) = state.get(&["rlv2", "current", "troop", "expedition"]) {
        let selected = rogue_5_mechanics::squad_members(squad);
        if dispatched.array_items()
            .filter_map(Value::as_str)
            .any(|id| selected.contains(id))
        {
            return Err(RuleError::bad_request("紧急调遣中的干员尚未归队"));
        }
    }
    Ok(())
}
