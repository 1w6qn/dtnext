//! 小八界的地图外奇遇。内容包提供选项与结果幕，未提供概率表。
use super::*;

pub(in crate::rlv2) fn roll(pkg: &Package, now: i64, zone: i64, origin: &str, instance: &str) -> bool {
    if !pkg.allows_custom_rlv2_rules() { return false; }
    let Some(one_in) = crate::rlv2::catalog::table("rogue_6.surprise")["oneIn"].as_u64()
        .and_then(|n| usize::try_from(n).ok()).filter(|&n| n > 0) else { return false; };
    (1000..=1003).contains(&zone)
        && rng_below(
            &mut SeededRng::new(seed(
                now,
                THEME,
                &format!("quiet-room|{zone}|{origin}|{instance}"),
            )),
            one_in,
        ) == 0
}

pub(in crate::rlv2) fn enter(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    mut current: Value,
    instance: &str,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
    let seq = next_event_index(state)?;
    let mut player = current["player"].take();
    let mut event = crate::rlv2::choice::chain_scene_event(
        &detail,
        &current,
        &player,
        "scene_ro6_surprise_enter",
        seq,
    )?;
    if has_relic(&current, SOURCE_KEY) {
        let scene = &mut event["content"]["scene"];
        scene["choices"] = json!({"choice_ro6_surprise_12":1});
        scene["choiceAdditional"] = json!({"choice_ro6_surprise_12":{"rewards":[]}});
    }
    let pushes = scrap::movement_effects(
        state,
        pkg,
        &mut current,
        &mut player,
        now,
        32,
        1,
        0,
        Some(instance),
    )?;
    player["state"] = json!("PENDING");
    player["pending"] = json!([event]);
    set_event_seq(state, seq + 1)?;
    scrap::removal_delta(state, &current)?;
    state.save_part("module", current["module"].take())?;
    state.save_part("inventory", current["inventory"].take())?;
    state.save_part("player", player)?;
    crate::rlv2::endbook::note_current_scene(state, pkg, now)?;
    Ok(pushes)
}

pub(in crate::rlv2) fn next_scene(pkg: &Package, choice: &str, now: i64, event: &str) -> RuleResult<Option<&'static str>> {
    let Some(branches) = crate::rlv2::catalog::table("rogue_6.surprise")["branches"].get(choice) else { return Ok(None); };
    if !pkg.allows_custom_rlv2_rules() {
        return Err(RuleError::bad_request("同版原包未提供该小八界选项的分支概率；保留当前事件"));
    }
    let scenes = branches.as_array().filter(|choices| !choices.is_empty())
        .or_internal("小八界自定义分支不能为空")?;
    let mut rng = SeededRng::new(seed(now, THEME, &format!("quiet-room|{event}|{choice}")));
    Ok(Some(scenes[rng_below(&mut rng, scenes.len())].as_str().or_internal("小八界分支必须是场景 ID")?))
}

pub(in crate::rlv2) fn rare_vehicle(
    pkg: &Package,
    detail: &Record<'_>,
    now: i64,
    event: &str,
) -> Option<String> {
    let mut pool = scrap::candidates(pkg, |kind| kind == scrap::Kind::Move);
    pool.retain(|id| rarity(detail, id) >= 3);
    pool.sort_unstable();
    let mut rng = SeededRng::new(seed(now, THEME, &format!("quiet-room|vehicle|{event}")));
    let index = rng_below(&mut rng, pool.len());
    pool.get(index).cloned()
}
