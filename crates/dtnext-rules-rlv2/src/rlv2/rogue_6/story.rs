use dtnext_rules_core::prelude::*;
use crate::rlv2::{event_kind::INCIDENT, push};
use super::super::*;

#[derive(Debug, Clone, Default)]
pub struct ExplorerBattleFacts {
    first_death: Option<(String, String)>,
    second_death: bool,
    excavated: bool,
}

mod battle {
    use dtnext_rules_core::some_or;
    use super::*;

    fn explorer_constants(pkg: &Package) -> Option<Record<'_>> {
        pkg.rogue_module(THEME)?
            .table("GridZone")?
            .table("ModuleConsts")
    }

    fn event_units<'a>(constants: &Record<'a>, key: &str) -> Vec<&'a str> {
        dtnext_data::record::strings(constants.list(key)).collect()
    }

    pub(in crate::rlv2) fn battle_facts(pkg: &Package, report: &Value) -> ExplorerBattleFacts {
        let mut facts = ExplorerBattleFacts::default();
        let constants = some_or!(explorer_constants(pkg), return facts);
        let first = event_units(&constants, "ShadvrFirstDieTrapIds");
        let excavation = event_units(&constants, "ShadvrTrapIds");
        let died = constants.nonempty_str("ShadvrDieEventId");
        let exited = constants.nonempty_str("ShadvrAliveEventId");
        let info = &report["battleData"]["stats"]["extraBattleInfo"];
        let keyed = info.object_entries()
            .map(|(k, v)| (k.as_str(), v));
        let pairs = info.array_items()
            .filter_map(|row| Some((row["Key"].as_str()?, &row["Value"])));
        for (key, value) in keyed.chain(pairs) {
            if !value.as_i64().is_some_and(|count| count > 0) {
                continue;
            }
            let (unit, event) = some_or!(key.strip_prefix("SIMPLE,").and_then(|s| s.split_once(',')), continue);
            if Some(event) == exited && excavation.contains(&unit) {
                facts.excavated = true;
            } else if Some(event) == died && first.contains(&unit) {
                facts.first_death.get_or_insert_with(|| (unit.to_owned(), event.to_owned()));
            } else if Some(event) == died && (excavation.contains(&unit) || unit == "trap_348_shadvr2") {
                facts.second_death = true;
            }
        }
        facts
    }

    pub(in crate::rlv2) fn battle_runes(
        state: &mut PlayerState,
        pkg: &Package,
        current: &Value,
        stage: &str,
        island: bool,
    ) -> Vec<Value> {
        let mut out = Vec::new();
        if stage == "ro6_b_6" {
            for id in crate::ext::ext_object_keys(state, WEAKENINGS) {
                if let Some(buffs) = relic_buffs(pkg, THEME, &id) {
                    out.extend(buffs.into_iter().map(RelicBuff::into_rune));
                }
            }
        }
        // 常驻收藏品效果由客户端读取 inventory；这里仅覆盖服务端掌握的探险者状态。
        let deaths = crate::ext::ext_get_i64(state, EXPLORER).unwrap_or(0);
        for (group, disable) in [
            ("shadvr", !island || deaths > 0),
            ("shadvr2", !island || deaths >= 2),
        ] {
            if disable && has_relic(current, PILGRIMAGE) {
                out.push(json!({"key":"level_hidden_group_disable","blackboard":[
                    {"key":"key","value":0,"valueStr":group}
                ]}));
            }
        }
        out
    }

    pub(in crate::rlv2) fn after_battle(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        player: &mut Value,
        stage: &str,
        island: bool,
        victory: bool,
        facts: &ExplorerBattleFacts,
        now: i64,
    ) -> RuleResult<Vec<Value>> {
        if (!island && stage != ASH_PIT)
            || (facts.first_death.is_none() && !facts.second_death && !facts.excavated)
        {
            return Ok(Vec::new());
        }
        let constants = some_or!(explorer_constants(pkg), return Ok(Vec::new()));
        let mut current = state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
        if !has_relic(&current, PILGRIMAGE) || has_relic(&current, PACT) {
            return Ok(Vec::new());
        }
        let deaths = crate::ext::ext_get_i64(state, EXPLORER).unwrap_or(0);
        let mut pushes = Vec::new();
        if let Some((unit, event)) = facts.first_death.as_ref().filter(|_| deaths == 0) {
            crate::ext::ext_set_i64(state, EXPLORER, 1)?;
            pushes.push(push::message("rlv2BattleEventSimple", json!({
                "eventId": event,
                "unitId": unit,
            })));
        } else if deaths == 1 && has_relic(&current, OMEN)
            && (facts.first_death.is_some() || facts.second_death)
        {
            crate::ext::ext_set_i64(state, EXPLORER, 2)?;
        } else if stage == ASH_PIT
            && victory
            && facts.excavated
            && explorer_available(state, &current)
        {
            let id = constants.nonempty_str("ShadvrFinalRelicId").or_internal("探险者最终收藏品配置缺失")?;
            let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
            pushes.extend(crate::rlv2::rogue_6_relics::gain(state, pkg, &detail, &mut current, player, id, now)?);
            state.save_part("inventory", current["inventory"].take())?;
            pushes.extend(notify_ending(player, "ro6_ending_4"));
            pushes.push(push::random_relic(id));
        }
        Ok(pushes)
    }

    pub(in crate::rlv2) fn extra_battle_reward(
        state: &mut PlayerState,
        detail: &Record<'_>,
        stage: &str,
        island: bool,
        battle_id: &str,
        rewards: &mut Vec<Value>,
    ) {
        let current = some_or!(state.get(&["rlv2", "current"]), return);
        let reward = if stage == AUTOPSY
            && expedition_ending_relic_from(detail).is_some_and(|id| has_relic(&current, id))
            && !has_relic(&current, "rogue_6_relic_final_5")
        {
            Some(("rogue_6_relic_final_5".to_string(), false))
        } else if island
            && stage.starts_with("ro6_n_")
            && stage.ends_with("_dlc1")
            && explorer_available(state, &current)
        {
            let pool: Vec<_> = crate::rlv2::rogue_6_relics::random_pool(state, detail, &current)
                .into_iter()
                .filter(|id| !has_relic(&current, id))
                .collect();
            pick_n(
                crate::rlv2::random::keyed(state, &current, "battle", &format!("excavated|{battle_id}")),
                &pool,
                1,
            )
            .pop()
            .map(|id| (id, true))
        } else {
            None
        };
        if let Some((id, excavated)) = reward {
            let mut group =
                json!({"index":rewards.len(),"done":0,"items":[{"id":id,"count":1,"sub":0}]});
            if excavated {
                group["exDrop"] = json!(true);
                group["exDropSrc"] = json!("ADVENTURER_EXTRA");
            }
            rewards.push(group);
        }
    }
}
pub(in crate::rlv2) use battle::{after_battle, battle_facts, battle_runes, extra_battle_reward};

const THEME: &str = "rogue_6";
fn expedition_ending_relic_from<'a>(detail: &Record<'a>) -> Option<&'a str> {
    let id = detail.table("GameConst")?.nonempty_str("ExpedEndingRelic")?;
    detail.dict_record("Items", id)?;
    detail.dict_record("Relics", id)?;
    Some(id)
}

pub(in crate::rlv2) fn expedition_ending_relic(pkg: &Package) -> Option<&str> {
    expedition_ending_relic_from(&pkg.rogue_detail(THEME)?)
}

pub(in crate::rlv2) fn has_expedition_ending_relic(pkg: &Package, current: &Value) -> bool {
    expedition_ending_relic(pkg).is_some_and(|id| content::has_relic_family(pkg, current, id))
}
pub(in crate::rlv2) const PILGRIMAGE: &str = "rogue_6_relic_final_7";
pub(in crate::rlv2) const PACT: &str = "rogue_6_relic_final_8";
pub(in crate::rlv2) const OMEN: &str = "rogue_6_relic_final_9";
pub(in crate::rlv2) const BLUEPRINT: &str = "rogue_6_relic_final_10";
const EXPLORER: &[&str] = &["rlv2", "run", "sunsetExplorer"];
const INFORMANT: &[&str] = &["rlv2", "run", "informantResolved"];
const RESCUE_SEEN: &[&str] = &["rlv2", "run", "sunsetRescueSeen"];
const AUTOPSY: &str = "ro6_t_12";
const ASH_PIT: &str = "ro6_s_1";
const ISLANDS: &[&str] = &["rlv2", "run", "sunsetNodes"];
const WEAKENINGS: &[&str] = &["rlv2", "run", "tuningRitual"];

const BATTLE: &[&str] = &["rlv2", "run", "gridStoryBattle"];

pub(in crate::rlv2) fn battle_event(state: &mut PlayerState) -> Option<String> {
    crate::ext::ext_get(state, BATTLE)?
        .as_str()
        .map(str::to_owned)
}

pub(in crate::rlv2) fn base_routes_unlocked(state: &mut PlayerState, current: &Value) -> bool {
    current["game"]["mode"].as_str() == Some("NORMAL")
        && super::super::rogue_6_progress::has_clear(state, "NORMAL", "ro6_ending_1")
}

fn pilgrimage_unlocked(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    now: i64,
) -> bool {
    let Some(start) = detail.dict_record("Enrolls", "rogue_6_enroll_1")
        .and_then(|row| row.i64("EnrollTime"))
        .filter(|start| *start <= now)
    else {
        return false;
    };
    current["game"]["mode"].as_str() == Some("NORMAL")
        && super::super::rogue_6_progress::has_clear_since(state, start)
}

pub(in crate::rlv2) fn incident_battle_menu(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    let (family, step) = scene.strip_prefix("scene_ro6_bat")?.split_once('_')?;
    let title = match family {
        "1" => "思乡心切",
        "2" => "划算买卖",
        "3" => "鸭托邦",
        "4" => "传奇团伙",
        "5" => "湖中仙女",
        _ => return None,
    };
    if detail.dict_record("ChoiceScenes", scene)?.str("Title") != Some(title) {
        return None;
    }
    let options: &[u8] = match (family, step) {
        ("1" | "2" | "5", "enter") => &[1, 2],
        ("3" | "4", "enter") => &[1, 2, 4],
        ("1" | "2" | "3" | "4", "1") => &[3],
        ("3" | "4", "2") | ("5", "3") => &[5],
        ("5", "1") => &[3, 4, 6],
        ("5", "5") => &[7, 4, 6],
        ("5", "6") => &[8, 4, 6],
        ("5", "7") => &[9],
        ("5", "8") => &[10],
        ("1" | "2", "2") | ("3" | "4", "3") | ("5", "2" | "4" | "9") => {
            return Some(vec!["choice_leave".into()]);
        }
        _ => return None,
    };
    Some(options.iter().map(|id| format!("choice_ro6_bat{family}_{id}")).collect())
}

pub(in crate::rlv2) fn lake_outcome(roll: u64) -> String {
    // PRTS 只列出第三次投币后的两个结果，没有公布权重。
    let outcomes = ["scene_ro6_bat5_7", "scene_ro6_bat5_8"];
    outcomes[rng_below(&mut SeededRng::new(roll), outcomes.len())].into()
}

pub(in crate::rlv2) fn show_choice(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    choice: &str,
    now: i64,
) -> bool {
    match choice {
        "choice_ro6_bat4_4" => current["player"]["property"]["gold"].i64_or_zero() > 50,
        "choice_ro6_normal2_1" => scrap::has_instance(current, "rogue_6_scrap_G_12"),
        "choice_ro6_normal5_3" => has_relic(current, super::super::rogue_6_relics::SOURCE_KEY),
        "choice_ro6_final1_8" | "choice_ro6_final1_10" => {
            matches!(
                current["player"]["cursor"]["zone"].as_i64(),
                Some(1000 | 1001)
            ) && !has_relic(current, PILGRIMAGE)
                && pilgrimage_unlocked(state, detail, current, now)
        }
        "choice_ro6_scout_3" => {
            matches!(
                current["player"]["cursor"]["zone"].as_i64(),
                Some(1001..=1003)
            ) && expedition_ending_relic_from(detail).is_some_and(|id| !has_relic(current, id))
                && base_routes_unlocked(state, current)
        }
        "choice_ro6_end2_5" => has_relic(current, PACT),
        "choice_ro6_wish_6" | "choice_ro6_wish_7" | "choice_ro6_wish_11" => {
            has_relic(current, "rogue_6_relic_legacy_113")
        }
        "choice_ro6_end1_1" => {
            let fifth = &current["map"]["zones"]["1004"];
            fifth["id"].as_str().and_then(|id| fate_marker(detail, id)).is_some_and(|marker| {
                !fifth["nodes"].object_values().any(|node| {
                    node["attach"].array_items().any(|id| id.as_str() == Some(marker))
                })
            })
        }
        _ => true,
    }
}

pub(in crate::rlv2) fn filter_options(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    scene: &mut Value,
    now: i64,
) {
    let hidden: Vec<_> = scene["choices"]
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.keys())
        .filter(|id| !show_choice(state, detail, current, id, now)
            || !super::relic_exchange::show_scrap_exchange(state, pkg, current, id))
        .cloned()
        .collect();
    for id in hidden {
        if let Some(choices) = scene["choices"].as_object_mut() {
            choices.remove(&id);
        }
        if let Some(data) = scene["choiceAdditional"].as_object_mut() {
            data.remove(&id);
        }
    }
    if scene["id"]
        .as_str()
        .is_some_and(|id| id.starts_with("scene_ro6_sacrifice"))
    {
        let marked = cursor_node(current).is_some_and(|cursor| {
            cursor.node["attach"].as_array().is_some_and(|ids| {
                ids.iter()
                    .any(|id| id.as_str() == Some("rogue_6_bubble_06"))
            })
        });
        if marked
            && !has_relic(current, "rogue_6_relic_final_6")
            && scene["id"]
                .as_str()
                .is_some_and(|id| id.ends_with("_enter"))
        {
            let count = current["module"]["scrap"]["inventory"].object_values()
                .filter(|item| {
                    item["id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("rogue_6_scrap_G_"))
                })
                .count();
            scene["choices"]["choice_ro6_sacrifice2_20"] = json!(i64::from(count >= 2));
            scene["choiceAdditional"]["choice_ro6_sacrifice2_20"] = json!({"rewards":[]});
        }
    }
    for choice in ["choice_ro6_end5_1", "choice_ro6_bat5_10"] {
        if scene["choices"][choice] != 1 {
            continue;
        }
        let mut rng = super::reward_pools::rng(state, current, &format!("story|{choice}"));
        if let Ok(id) = super::reward_pools::draw_relic(state, detail, current, Some(4), &mut rng) {
            let id = crate::rlv2::content::effective_relic_id(pkg, current, &id);
            scene["choiceAdditional"][choice] = json!({"rewards":[{"id":id,"count":1,"type":"ITEM"}]});
        } else {
            scene["choices"][choice] = json!(0);
            scene["choiceAdditional"][choice] = json!({"rewards":[]});
        }
    }
    if scene["id"].as_str().is_some_and(|stage| !wish_pick_ids(stage).is_empty()) {
        let key = format!("wish|{}|{}", current["player"]["cursor"], scene["id"]);
        stock_wish(state, detail, current, scene, &key);
        configure_wish(detail, current, scene);
    }
    if matches!(scene["id"].as_str(), Some("scene_ro6_end4_enter"))
        && !explorer_available(state, current)
    {
        scene["choices"]["choice_ro6_end4_1"] = json!(0);
    }
}

fn wish_pick_ids(scene: &str) -> &[&str] {
    match scene {
        "scene_ro6_wish_enter" => &["choice_ro6_wish_1", "choice_ro6_wish_2", "choice_ro6_wish_6"],
        "scene_ro6_wish_2" => &["choice_ro6_wish_4", "choice_ro6_wish_5", "choice_ro6_wish_7"],
        "scene_ro6_wish_3" => &["choice_ro6_wish_9", "choice_ro6_wish_10", "choice_ro6_wish_11"],
        _ => &[],
    }
}

fn wish_scene(detail: &Record<'_>, scene: &str) -> bool {
    detail.dict_record("ChoiceScenes", scene).and_then(|row| row.str("Title")) == Some("无人商店")
}

fn wish_upgrade(detail: &Record<'_>, scene: &str, choice: &str) -> Option<(&'static str, i64)> {
    let next = match (scene, choice) {
        ("scene_ro6_wish_enter", "choice_ro6_wish_3") => "scene_ro6_wish_2",
        ("scene_ro6_wish_2", "choice_ro6_wish_8") => "scene_ro6_wish_3",
        _ => return None,
    };
    let row = detail.dict_record("Choices", choice)?;
    if row.i64("Type") != Some(4) || row.str("NextSceneId") != Some(next)
        || !wish_scene(detail, scene) || !wish_scene(detail, next) {
        return None;
    }
    let amount = row.nonempty_str("Description")?.strip_prefix("消耗<@ro6.lose>")?
        .strip_suffix("</>源石锭，换一批更高级的收藏品")?.parse::<i64>().ok()?;
    (amount > 0).then_some((next, amount))
}

pub(in crate::rlv2) fn saved_wish_reward<'a>(
    detail: &Record<'_>, current: &Value, scene: &'a Value, choice: &str,
) -> Option<&'a str> {
    use super::super::rogue_6_relics::{base_id, instances, EXHAUSTED_POOL_RELIC};
    let stage = scene["id"].as_str()?;
    let row = detail.dict_record("Choices", choice)?;
    if !wish_scene(detail, stage) || !wish_pick_ids(stage).contains(&choice)
        || row.i64("Type") != Some(10) || row.str("NextSceneId") != Some("scene_ro6_wish_1")
        || !allowed(current, choice)
    {
        return None;
    }
    let [item] = scene["choiceAdditional"][choice]["rewards"].as_array()?.as_slice() else {
        return None;
    };
    let id = item.field_str("id")?;
    let copies = instances(current).filter(|(_, item)| item["id"].as_str().map(base_id) == Some(base_id(id))).count();
    (item.field_i64("count") == Some(1)
        && item.get("type").is_none_or(|kind| kind.as_str() == Some("ITEM"))
        && detail.dict_record("Items", id)?.i64("Type") == Some(9)
        && detail.dict_record("Relics", id).is_some()
        && copies < if id == EXHAUSTED_POOL_RELIC { 100 } else { 1 })
        .then_some(id)
}

fn stock_wish(
    state: &mut PlayerState, detail: &Record<'_>, current: &Value, scene: &mut Value, key: &str,
) {
    let Some(stage) = scene["id"].as_str().map(str::to_owned) else { return };
    let tier = match stage.as_str() {
        "scene_ro6_wish_enter" => 2,
        "scene_ro6_wish_2" => 3,
        "scene_ro6_wish_3" => 4,
        _ => return,
    };
    let ids = wish_pick_ids(&stage);
    // 既有陈列不重抽，换桶后的本地规则按原包三档稀有度逐级提高。
    if ids.iter().any(|choice| saved_wish_reward(detail, current, scene, choice).is_some()) {
        return;
    }
    let mut pool = super::relics::random_pool(state, detail, current);
    pool.retain(|id| detail.dict_record("Items", id).and_then(|item| item.i64("Rarity")) == Some(tier));
    let mut rng = super::reward_pools::rng(state, current, key);
    for &choice in ids {
        if !allowed(current, choice) || detail.dict_record("Choices", choice).is_none() { continue; }
        if pool.is_empty() { break; }
        let id = pool.swap_remove(rng_below(&mut rng, pool.len()));
        scene["choices"][choice] = json!(1);
        scene["choiceAdditional"][choice] = json!({"rewards":[{"type":"ITEM","id":id,"count":1}]});
    }
}

fn configure_wish(detail: &Record<'_>, current: &Value, scene: &mut Value) {
    let Some(stage) = scene["id"].as_str().map(str::to_owned) else { return };
    if wish_pick_ids(&stage).is_empty() || !wish_scene(detail, &stage) { return; }
    for &choice in wish_pick_ids(&stage) {
        if scene["choices"].get(choice).is_some()
            && saved_wish_reward(detail, current, scene, choice).is_none()
        {
            scene["choices"][choice] = json!(0);
        }
    }
    let upgrade = match stage.as_str() {
        "scene_ro6_wish_enter" => Some("choice_ro6_wish_3"),
        "scene_ro6_wish_2" => Some("choice_ro6_wish_8"),
        _ => None,
    };
    if let Some(choice) = upgrade {
        if let Some((_, cost)) = wish_upgrade(detail, &stage, choice) {
            let ready = current["player"]["property"]["gold"].i64_or_zero() >= cost;
            scene["choices"][choice] = json!(i64::from(ready));
            scene["choiceAdditional"][choice] = json!({"rewards":[]});
        }
    }
    super::super::scene::ensure_exit(scene);
}

pub(in crate::rlv2) fn repair_wish_pending(detail: &Record<'_>, current: &mut Value) {
    use crate::rlv2::runtime::pending::PendingQueue;
    if !current["player"]["pending"].is_array() { return; }
    let mut pending = PendingQueue::take(&mut current["player"]);
    for event in pending.as_mut_slice().iter_mut().filter(|e| e["type"] == "SCENE") {
        configure_wish(detail, current, &mut event["content"]["scene"]);
    }
    pending.install(&mut current["player"]);
}

pub(in crate::rlv2) fn upgrade_wish(
    state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &mut Value, player: &mut Value,
    scene: &Value, choice: &str, event: &str,
) -> RuleResult<Option<Value>> {
    use super::super::economy::{ResourceQuote, SpendKind};
    if !matches!(choice, "choice_ro6_wish_3" | "choice_ro6_wish_8") { return Ok(None); }
    let stage = scene["id"].str_or_empty();
    let (next, amount) = wish_upgrade(detail, stage, choice).or_bad_request("原包没有对应的换桶选项")?;
    let mut offer = crate::rlv2::choice::pinned_scene_content(
        crate::rlv2::catalog::loaded(pkg)?.menus(), detail, current, player, next,
    )?;
    stock_wish(state, detail, current, &mut offer, &format!("wish|{event}|{next}"));
    RuleError::reject_if(!wish_pick_ids(next).iter().any(|choice| {
        saved_wish_reward(detail, current, &offer, choice).is_some()
    }), "当前没有可换取的下一档收藏品")?;
    ResourceQuote::single(SpendKind::Gold, amount)?.pay_parts(player, current)?;
    run_counter_add(state, &["goldSpent"], amount);
    current["player"]["property"]["gold"] = player["property"]["gold"].clone();
    let seq = next_event_index(state)?;
    Ok(Some(common::pending_event("SCENE", seq, json!({"scene":offer}))))
}

pub(crate) fn stage_ending(pkg: &Package, stage: &str, zone: i64, current: &Value) -> Option<&'static str> {
    match (zone, stage) {
        (1004, "ro6_b_4" | "ro6_b_4_b") if !continues(pkg, current) => Some("ro6_ending_1"),
        (1004, "ro6_b_5" | "ro6_b_5_b") if !continues(pkg, current) => Some("ro6_ending_2"),
        (1005, "ro6_b_6") if has_expedition_ending_relic(pkg, current) && !has_relic(current, PACT) => {
            Some("ro6_ending_3")
        }
        (1005, "ro6_b_7" | "ro6_b_7_b") if has_relic(current, PACT) => Some("ro6_ending_4"),
        _ => None,
    }
}

fn continues(pkg: &Package, current: &Value) -> bool {
    has_expedition_ending_relic(pkg, current) || has_relic(current, PACT)
}

pub(in crate::rlv2) fn notify_ending(player: &mut Value, ending: &str) -> Option<Value> {
    if player["toEnding"].as_str() == Some(ending) {
        return None;
    }
    player["toEnding"] = json!(ending);
    player["chgEnding"] = json!(true);
    Some(push::change_ending())
}

fn explorer_available(state: &mut PlayerState, current: &Value) -> bool {
    if has_relic(current, PACT) {
        return false;
    }
    match crate::ext::ext_get_i64(state, EXPLORER).unwrap_or(0) {
        0 => true,
        1 => has_relic(current, OMEN),
        _ => false,
    }
}

pub(in crate::rlv2) fn register_island(
    state: &mut PlayerState,
    zone: &str,
    nodes: &[String],
) -> RuleResult {
    crate::ext::ext_set(state, &[ISLANDS, &[zone]].concat(), json!(nodes))?;
    Ok(())
}

pub(in crate::rlv2) fn is_island(state: &mut PlayerState, zone: &str, node: &str) -> bool {
    crate::ext::ext_get(state, &[ISLANDS, &[zone]].concat()).is_some_and(|nodes| {
        nodes.array_items()
            .any(|entry| entry.as_str() == Some(node))
    })
}

pub(in crate::rlv2) fn stage_scene(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    node: &Value,
    kind: i64,
) -> Option<String> {
    if let Some(attachments) = node["attach"].as_array() {
        let node_type = pkg.enum_name("enum__Torappu_RoguelikeEventType", kind)?;
        let mut scenes = attachments.iter().filter_map(Value::as_str)
            .filter_map(|id| relic_buffs(pkg, THEME, id))
            .flatten()
            .filter(|buff| buff.key == "change_node_content" && buff.label_value("node") == Some(node_type))
            .filter_map(|buff| buff.text("id"))
            .filter(|id| detail.dict_record("ChoiceScenes", id).is_some());
        let scene = scenes.next()?;
        return scenes.all(|other| other == scene).then_some(scene);
    }
    if kind != INCIDENT {
        return None;
    }
    if crate::ext::ext_get_i64(state, EXPLORER) == Some(1)
        && crate::ext::ext_get_i64(state, RESCUE_SEEN).is_none()
        && !has_relic(current, OMEN)
        && !has_relic(current, PACT)
    {
        return Some("scene_ro6_revive_enter".to_owned());
    }
    if has_relic(current, PILGRIMAGE)
        && !has_relic(current, BLUEPRINT)
        && node["fts"].is_null()
        && matches!(
            current["player"]["cursor"]["zone"].as_i64(),
            Some(1002..=1005)
        )
        && rng_below(
            &mut SeededRng::new(crate::rlv2::random::keyed(
                state, current, "rogue_6.blueprint",
                &format!("{}|{}", current["player"]["cursor"]["zone"], node["index"]),
            )),
            4,
        ) == 0
    {
        return Some("scene_ro6_end5_enter".to_owned());
    }
    None
}

struct FloorAttachment<'a> {
    marker: &'a str,
    zone: &'a str,
    node: &'a str,
    count: usize,
    stage: Option<&'a str>,
    unlock_relic: Option<&'a str>,
    not_hold_relic: Option<&'a str>,
    not_hold_feature: Option<&'a str>,
}

impl<'a> FloorAttachment<'a> {
    fn read(row: Record<'a>) -> Option<Self> {
        if row.str("Key") != Some("zone_into_node_attach_buff") {
            return None;
        }
        let board = row.list("Blackboard")?;
        let text = |key| board.find_by_str("Key", key)?.nonempty_str("ValueStr");
        let count = board.find_by_str("Key", "limit")?.f32("Value")?;
        if !count.is_finite() || count.fract() != 0.0 || count < 1.0 || count > i16::MAX as f32 {
            return None;
        }
        Some(Self {
            marker: text("id")?, zone: text("zone_id")?, node: text("node")?,
            count: count as usize, stage: text("stage_id"), unlock_relic: text("unlock_relic_id"),
            not_hold_relic: text("not_hold_relic_id"), not_hold_feature: text("not_hold_feature_id"),
        })
    }
}

pub(in crate::rlv2) fn fate_marker<'a>(detail: &Record<'a>, zone: &str) -> Option<&'a str> {
    let feature = detail.dict_record("Relics", "rogue_6_end_2_trigger_1")?;
    let mut rows = feature.records("Buffs").filter_map(FloorAttachment::read)
        .filter(|row| row.zone == zone && row.node == "STORY_HIDDEN" && row.count == 1);
    let marker = rows.next()?.marker;
    detail.dict_record("Items", marker)?;
    rows.next().is_none().then_some(marker)
}

pub(in crate::rlv2) fn prepare_clues(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    nodes: &mut Map<String, Value>,
    zone: &str,
    map_seed: u64,
    pushes: &mut Vec<Value>,
) {
    let mut rng = SeededRng::new(map_seed ^ 0x616d_6f72_7068);
    let choose = |rng: &mut SeededRng, nodes: &Map<String, Value>, kind| {
        let candidates: Vec<_> = nodes
            .iter()
            .filter(|(_, node)| {
                node["type"].as_i64() == Some(kind)
                    && node["attach"].is_null()
                    && !node["stage"]
                        .as_str()
                        .is_some_and(|stage| stage.ends_with("_dlc1"))
            })
            .map(|(id, _)| id.clone())
            .collect();
        candidates.get(rng_below(rng, candidates.len())).cloned()
    };
    let informant = base_routes_unlocked(state, current)
        && crate::ext::ext_get_i64(state, INFORMANT).is_none();
    let expedition = has_expedition_ending_relic(pkg, current);
    let mut plans = Vec::new();
    for entry in detail.records("Relics") {
        let Some(feature) = entry.str("Key") else { continue };
        let pre_event = feature.starts_with("rogue_6_end_2_preEvent_layer_");
        if !(pre_event && informant || feature.starts_with("rogue_6_end_3_relic_trigger_") && expedition) {
            continue;
        }
        let Some(authored) = entry.table("Value") else { continue };
        for effect in authored.records("Buffs").filter_map(FloorAttachment::read) {
            if effect.zone != zone
                || detail.dict_record("Items", effect.marker).is_none()
                || effect.not_hold_relic.is_some_and(|id| has_relic(current, id))
                || effect.not_hold_feature.is_some_and(|id| has_relic(current, id))
                || effect.stage.is_some_and(|stage| detail.dict_record("Stages", stage).is_none())
            {
                continue;
            }
            // The pre-event unlocks this relic; it does not require holding it.
            // Keep the original normal-clear gate and stop once it was resolved.
            if pre_event && !effect.unlock_relic.is_some_and(|id| {
                detail.dict_record("Relics", id).is_some() && !has_relic(current, id)
            }) {
                continue;
            }
            let order = match (pre_event, effect.node) {
                (true, "INCIDENT") => 0,
                (false, "INCIDENT") => 1,
                (false, "BATTLE_NORMAL") => 2,
                (false, "SACRIFICE") => 3,
                _ => continue,
            };
            if let Some(kind) = pkg.enum_value("enum__Torappu_RoguelikeEventType", effect.node) {
                plans.push((order, kind, effect));
            }
        }
    }
    // Match the legacy first-roll order, not the serialization order.
    plans.sort_by_key(|(order, _, _)| *order);
    for (_, kind, effect) in plans {
        for _ in 0..effect.count {
            let Some(id) = choose(&mut rng, nodes, kind) else { break };
            let node = &mut nodes[&id];
            super::super::rogue_6_mechanics::attach(node, effect.marker);
            pushes.push(push::buoy_appeared(effect.marker));
            if let Some(stage) = effect.stage {
                node["stage"] = json!(stage);
            }
        }
    }
}

fn ritual_cost(choice: &str) -> Option<&'static str> {
    match choice {
        "choice_ro6_end3_3" => Some("rogue_6_relic_final_4"),
        "choice_ro6_end3_6" => Some("rogue_6_relic_final_6"),
        "choice_ro6_end3_9" => Some("rogue_6_relic_final_5"),
        "choice_ro6_end3_4" | "choice_ro6_end3_7" | "choice_ro6_end3_10" => {
            Some("rogue_6_relic_cargo_13")
        }
        _ => None,
    }
}

pub(in crate::rlv2) fn allowed(current: &Value, choice: &str) -> bool {
    let has = |id| has_relic(current, id);
    match choice {
        "choice_ro6_end1_1" => {
            current["player"]["property"]["gold"].i64_or_zero()
                >= 50
        }
        "choice_ro6_end2_5" => has(PACT),
        "choice_ro6_final1_8" | "choice_ro6_final1_10" => {
            current["player"]["property"]["gold"].i64_or_zero() >= 10
        }
        "choice_ro6_revive_1" => {
            current["player"]["property"]["hp"]["max"].i64_or_zero()
                >= 2
        }
        "choice_ro6_scout_1" | "choice_ro6_scout_3" => {
            current["troop"]["expedition"]
                .as_array()
                .is_none_or(Vec::is_empty)
                && current["troop"]["chars"].as_object().is_some_and(|chars| {
                    chars
                        .values()
                        .any(|ch| ch["type"].as_str() != Some(super::super::mercenary::STATE))
                })
        }
        "choice_ro6_wish_3" | "choice_ro6_wish_8" => {
            current["player"]["property"]["gold"].i64_or_zero()
                >= 4
        }
        "choice_ro6_wish_6" | "choice_ro6_wish_7" | "choice_ro6_wish_11" => {
            has("rogue_6_relic_legacy_113")
        }
        _ => ritual_cost(choice).is_none_or(has),
    }
}


pub(in crate::rlv2) fn queue_battle(
    state: &mut PlayerState,
    current: &mut Value,
    detail: &Record<'_>,
    stage: &str,
    seq: i64,
) -> RuleResult<Value> {
    RuleError::internal_if(detail.dict_record("Stages", stage).is_none(), "命运节点关卡不在内容包中")?;
    let CursorNode { zone_key: zone, index: node, .. } =
        cursor_node(current).or_internal("命运节点位置缺失")?;
    let map_node = &mut current["map"]["zones"][&zone]["nodes"][&node];
    map_node["stage"] = json!(stage);
    map_node["visibility"] = json!(0);
    if matches!(stage, "ro6_b_5" | "ro6_b_5_b") {
        map_node["type"] = json!(4);
        map_node["zone_end"] = json!(true);
    }
    let index = format!("e_{seq}");
    crate::ext::ext_set(state, BATTLE, json!(index))?;
    Ok(json!({"index":index,"type":"BATTLE","content":{"battle":{"state":0}}}))
}

pub(in crate::rlv2) struct StoryChange {
    pub(in crate::rlv2) events: Vec<Value>,
    pub(in crate::rlv2) pushes: Vec<Value>,
    pub(in crate::rlv2) map_changed: bool,
}

pub(in crate::rlv2) fn handles(choice: &str) -> bool {
    [
        "choice_ro6_end1_",
        "choice_ro6_end2_",
        "choice_ro6_end3_",
        "choice_ro6_end4_",
        "choice_ro6_bomb1_",
        "choice_ro6_end5_",
        "choice_ro6_chimera2_",
        "choice_ro6_revive_",
        "choice_ro6_wish_",
    ]
    .iter()
    .any(|prefix| choice.starts_with(prefix))
        || matches!(
            choice,
            "choice_ro6_sacrifice2_20" | "choice_ro6_sacrifice2_21" | "choice_ro6_scout_4"
        )
}

pub(in crate::rlv2) fn resolve(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
    choice: &str,
    next: &str,
    reward: &str,
    preview: Option<&str>,
) -> RuleResult<StoryChange> {
    RuleError::reject_if(!allowed(current, choice), "不满足命运节点的选项条件")?;
    let mut out = StoryChange {
        events: Vec::new(),
        pushes: Vec::new(),
        map_changed: false,
    };
    if let Some(cost) = ritual_cost(choice) {
        let slot = current["inventory"]["relic"].as_object()
            .and_then(|items| {
                items
                    .iter()
                    .find(|(_, item)| item.field_str("id") == Some(cost))
            }).map(|(slot, _)| slot.clone()).or_bad_request("缺少仪式所需收藏品")?;
        current["inventory"]["relic"]
            .as_object_mut()
            .expect("validated relic inventory")
            .remove(&slot);
        state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", &slot])?;
        if !reward.is_empty() {
            let mut path = WEAKENINGS.to_vec();
            path.push(reward);
            crate::ext::ext_set_i64(state, &path, 1)?;
        }
    }
    let stage = match choice {
        "choice_ro6_end2_3" => Some("ro6_b_5"),
        "choice_ro6_end2_6" => Some("ro6_b_5_b"),
        "choice_ro6_end4_3" => Some(ASH_PIT),
        _ => None,
    };
    if let Some(stage) = stage {
        RuleError::reject_if(stage == ASH_PIT && !explorer_available(state, current), "探险者不在，不能进入灰坑")?;
        RuleError::reject_if(choice == "choice_ro6_end2_6" && !has_relic(current, PACT), "缺少祭日之契")?;
        let seq = next_event_index(state)?;
        out.events
            .push(queue_battle(state, current, detail, stage, seq)?);
        out.map_changed = true;
    } else {
        match choice {
            "choice_ro6_end2_1" | "choice_ro6_end2_4" | "choice_ro6_end2_7"
                if !continues(pkg, current) =>
            {
                out.pushes.extend(notify_ending(player, "ro6_ending_2"));
            }
            "choice_ro6_end2_2" | "choice_ro6_end4_2" => {
                let CursorNode { zone_key: zone, index: node, .. } = cursor_node(current)
                    .or_internal("命运节点位置缺失")?;
                let zone_id = current["map"]["zones"][&zone]["id"].as_str()
                    .or_internal("命运区域缺少 ID")?.to_owned();
                current["module"]["gridZone"]["zones"][&zone_id]["nodes"][&node]["state"] =
                    json!(1);
                if choice == "choice_ro6_end2_2" {
                    super::super::rogue_6_mechanics::mark_fate(state, detail, current, &mut out.pushes)?;
                    out.map_changed = true;
                }
            }
            "choice_ro6_chimera2_1" => {
                let gold = player["property"]["gold"].i64_or_zero().max(0);
                add_property_i64(player, "gold", -gold);
                run_counter_add(state, &["goldSpent"], gold);
                out.pushes.extend(super::super::rogue_6_relics::gain(state, pkg, detail, current, player, reward, now)?);
            }
            "choice_ro6_sacrifice2_20" => {
                let seed = crate::rlv2::random::draw(state, current, "rogue_6.consume", choice)?;
                out.pushes.extend(scrap::consume_by_kind(pkg, current, scrap::Kind::Goods, 2, Some(seed))?);
                scrap::removal_delta(state, current)?;
            }
            "choice_ro6_sacrifice2_21" | "choice_ro6_end5_3" => {
                out.pushes.extend(super::super::rogue_6_relics::gain(state, pkg, detail, current, player, reward, now)?);
            }
            "choice_ro6_end5_1" | "choice_ro6_end1_2" => {
                let tier = (choice == "choice_ro6_end5_1").then_some(4);
                let key = format!("story|{choice}|{}", player["cursor"]);
                let mut rng = super::reward_pools::rng(state, current, &key);
                let id = match preview {
                    Some(id) => id.to_owned(),
                    None => super::reward_pools::draw_relic(state, detail, current, tier, &mut rng)?,
                };
                out.pushes.extend(super::relics::gain(state, pkg, detail, current, player, &id, now)?);
            }
            "choice_ro6_revive_3" => {
                crate::ext::ext_set_i64(state, RESCUE_SEEN, 1)?;
            }
            "choice_ro6_revive_1" => {
                crate::ext::ext_set_i64(state, RESCUE_SEEN, 1)?;
                if crate::ext::ext_get_i64(state, EXPLORER) != Some(1) || has_relic(current, OMEN) {
                    return Err(RuleError::bad_request("当前没有走散的探险者可救援"));
                }
                let maximum = player["property"]["hp"]["max"].i64_or_zero();
                add_hp(player, "max", -(maximum / 2));
                clamp_hp_current(player);
                out.pushes.extend(super::super::rogue_6_relics::gain(state, pkg, detail, current, player, OMEN, now)?);
            }
            "choice_ro6_end4_1" if !explorer_available(state, current) => {
                return Err(RuleError::bad_request("探险者不在，不能调查大红按钮"));
            }
            "choice_ro6_end1_1" => {
                add_property_i64(player, "gold", -50);
                run_counter_add(state, &["goldSpent"], 50);
                out.map_changed |=
                    super::super::rogue_6_mechanics::mark_fate(state, detail, current, &mut out.pushes)?;
            }
            "choice_ro6_bomb1_1" => {
                let id = super::super::rogue_6_effects::SANDBOX_ALPHA;
                if !has_relic(current, id) {
                    out.pushes.extend(super::super::rogue_6_relics::gain(state, pkg, detail, current, player, id, now)?);
                }
            }
            "choice_ro6_bomb1_2" => {
                let seed = crate::rlv2::random::draw(state, current, "rogue_6.vehicle", choice)?;
                let id = super::reward_pools::draw_scrap(pkg, detail, "rare_vehicle", &mut SeededRng::new(seed))?;
                out.pushes.extend(scrap::gain(state, pkg, current, &id, now)?);
            }
            choice if choice.starts_with("choice_ro6_wish_") => {
                let id = preview.or_bad_request("没有可兑现的无人商店奖励")?;
                out.pushes.extend(super::super::rogue_6_relics::gain(state, pkg, detail, current, player, id, now)?);
            }
            _ => {}
        }
        if choice.starts_with("choice_ro6_bomb1_") {
            crate::ext::ext_set_i64(state, INFORMANT, 1)?;
        }
        if detail.dict_record("ChoiceScenes", next).is_some()
            && (crate::rlv2::catalog::loaded(pkg)?.menus().get(next).is_some()
                || (next == "scene_ro6_wish_1" && wish_scene(detail, next)))
        {
            let seq = next_event_index(state)?;
            out.events
                .push(json!({"index":format!("e_{seq}"),"type":"SCENE","content":{
                    "scene":super::super::choice::pinned_scene_content(crate::rlv2::catalog::loaded(pkg)?.menus(), detail, current, player, next)?
                }}));
        }
    }
    Ok(out)
}

pub(in crate::rlv2) fn battle_started(state: &mut PlayerState) -> RuleResult {
    crate::ext::ext_remove(state, BATTLE)?;
    Ok(())
}
