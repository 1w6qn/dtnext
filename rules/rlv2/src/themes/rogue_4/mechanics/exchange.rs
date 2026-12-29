use super::*;

const EXCHANGE: &[&str] = &["rlv2", "run", "sarkaz", "exchange"];

pub(crate) fn enqueue_exchange(
    state: &mut PlayerState, current: &Value, origin: &Value,
) -> RuleResult<Value> {
    let seq = next_event_index(state)?;
    let event = pending_event("SACRIFICE", seq, json!({
        "sacrifice":{"type":0,"priceId":"","cost":0}
    }));
    crate::ext::ext_set(state, EXCHANGE, json!({
        "index": event["index"], "cursor": current["player"]["cursor"], "origin": origin,
    }))?;
    Ok(event)
}

pub(crate) fn resolve_exchange(
    state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, choice: Option<&str>, leave: bool,
) -> RuleResult<Vec<Value>> {
    let mut current = current(state)?;
    let head = &current["player"]["pending"][0];
    let context = crate::ext::ext_get(state, EXCHANGE).filter(|context| {
        head["type"].as_str() == Some("SACRIFICE") && context["index"] == head["index"]
            && context["cursor"] == current["player"]["cursor"]
    }).or_bad_request("当前没有待确认的失与得交换")?;
    let next = if let Some(instance) = choice.filter(|id| !leave && !id.is_empty()) {
        let id = current["inventory"]["relic"][instance]["id"].as_str()
            .or_bad_request("待交换收藏品不存在")?;
        let detail = pkg.rogue_detail(THEME).or_internal("缺少萨卡兹主题数据")?;
        let tier = detail.dict_record("Items", id)
            .filter(|row| row.bool("CanSacrifice") == Some(true) && row.i64("Type") == Some(9))
            .and_then(|row| row.i64("Rarity")).filter(|tier| (2..=4).contains(tier))
            .or_bad_request("该收藏品不可交换")?;
        let mut rng = SeededRng::new(random::keyed(
            state, &current, THEME, &format!("exchange|{instance}|{}", head["index"]),
        ));
        let unavailable = unavailable(state, &detail, &current, THEME);
        let reward = reward_candidates(pkg, &current, &unavailable, tier, 1, &mut rng)?
            .into_iter().next().or_bad_request("当前没有可交换的同档收藏品")?;
        let option = format!("choice_ro4_sacrifice1_{}", tier + 2);
        let scene = format!("scene_ro4_sacrifice1_{}", tier);
        let seq = next_event_index(state)?;
        state.remove_value_with_delta(&["rlv2","current","inventory","relic",instance])?;
        current["inventory"]["relic"]
            .as_object_mut()
            .expect("validated relic")
            .remove(instance);
        let mut player = current["player"].take();
        crate::rogue_4_relics::trade_rewards(
            state, pkg, &detail, &mut current, &mut player, false, now,
        )?;
        crate::rogue_4_relics::project_layers(pkg, &detail, &mut current, &player);
        current["player"] = player;
        refresh_fragment_weights(pkg, &mut current)?;
        update_troop_weights(state, pkg, &mut current)?;
        crate::rogue_4_refresh::refresh_projection(state, pkg, &mut current);
        pending_event("SCENE", seq, json!({"scene":{
            "id":scene,"choices":{(&option):1},
            "choiceAdditional":{(&option):{"rewards":[{"id":reward["id"],"type":"ITEM","count":1}]}},
            "independent":false,
        }}))
    } else {
        context["origin"].clone()
    };
    crate::ext::ext_remove(state, EXCHANGE)?;
    let mut pending = PendingQueue::take(&mut current["player"]);
    pending.replace_at(0, next);
    pending.install(&mut current["player"]);
    write_current(state, current)?;
    Ok(Vec::new())
}
