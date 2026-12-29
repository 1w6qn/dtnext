use super::*;

pub(super) fn wish_pick_ids(scene: &str) -> &[&str] {
    match scene {
        "scene_ro6_wish_enter" => &["choice_ro6_wish_1", "choice_ro6_wish_2", "choice_ro6_wish_6"],
        "scene_ro6_wish_2" => &["choice_ro6_wish_4", "choice_ro6_wish_5", "choice_ro6_wish_7"],
        "scene_ro6_wish_3" => &["choice_ro6_wish_9", "choice_ro6_wish_10", "choice_ro6_wish_11"],
        _ => &[],
    }
}

pub(super) fn wish_scene(detail: &Record<'_>, scene: &str) -> bool {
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

pub(crate) fn saved_wish_reward<'a>(
    detail: &Record<'_>, current: &Value, scene: &'a Value, choice: &str,
) -> Option<&'a str> {
    use crate::rogue_6_relics::{base_id, instances, EXHAUSTED_POOL_RELIC};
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

pub(super) fn stock_wish(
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
    let mut pool = super::super::relics::random_pool(state, detail, current);
    pool.retain(|id| detail.dict_record("Items", id).and_then(|item| item.i64("Rarity")) == Some(tier));
    let mut rng = super::super::reward_pools::rng(state, current, key);
    for &choice in ids {
        if !allowed(current, choice) || detail.dict_record("Choices", choice).is_none() { continue; }
        if pool.is_empty() { break; }
        let id = pool.swap_remove(rng_below(&mut rng, pool.len()));
        scene["choices"][choice] = json!(1);
        scene["choiceAdditional"][choice] = json!({"rewards":[{"type":"ITEM","id":id,"count":1}]});
    }
}

pub(super) fn configure_wish(detail: &Record<'_>, current: &Value, scene: &mut Value) {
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
    crate::scene::ensure_exit(scene);
}

pub(crate) fn repair_wish_pending(detail: &Record<'_>, current: &mut Value) {
    use crate::runtime::pending::PendingQueue;
    if !current["player"]["pending"].is_array() { return; }
    let mut pending = PendingQueue::take(&mut current["player"]);
    for event in pending.as_mut_slice().iter_mut().filter(|e| e["type"] == "SCENE") {
        configure_wish(detail, current, &mut event["content"]["scene"]);
    }
    pending.install(&mut current["player"]);
}

pub(crate) fn upgrade_wish(
    state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &mut Value, player: &mut Value,
    scene: &Value, choice: &str, event: &str,
) -> RuleResult<Option<Value>> {
    use crate::economy::{ResourceQuote, SpendKind};
    if !matches!(choice, "choice_ro6_wish_3" | "choice_ro6_wish_8") { return Ok(None); }
    let stage = scene["id"].str_or_empty();
    let (next, amount) = wish_upgrade(detail, stage, choice).or_bad_request("原包没有对应的换桶选项")?;
    let mut offer = crate::choice::pinned_scene_content(
        crate::catalog::loaded(pkg)?.menus(), detail, current, player, next,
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
