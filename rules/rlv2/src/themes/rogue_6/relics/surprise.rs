//! 小八界的地图外奇遇。内容包提供选项与结果幕，未提供概率表。
use super::*;

pub(crate) fn roll(state: &mut PlayerState, pkg: &Package, current: &Value, zone: i64, origin: &str, instance: &str) -> bool {
    let Some(one_in) = pkg.rule_input::<crate::catalog::Catalog>().and_then(|catalog| catalog.table("rogue_6.surprise")["oneIn"].as_u64())
        .and_then(|n| usize::try_from(n).ok()).filter(|&n| n > 0) else { return false; };
    let used = &current["module"]["scrap"]["inventory"][instance]["useCnt"];
    (1000..=1003).contains(&zone)
        && rng_below(
            &mut SeededRng::new(crate::random::keyed(
                state, current, "rogue_6.quiet-room",
                &format!("{zone}|{origin}|{instance}|{used}"),
            )),
            one_in,
        ) == 0
}

pub(crate) fn enter(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    mut current: Value,
    instance: &str,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
    let seq = next_event_index(state)?;
    let mut player = current["player"].take();
    let mut event = crate::choice::chain_scene_event(crate::catalog::loaded(pkg)?.menus(),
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
    crate::runtime::pending::PendingQueue::new(vec![event]).resume(&mut player);
    scrap::removal_delta(state, &current)?;
    state.save_part("module", current["module"].take())?;
    state.save_part("inventory", current["inventory"].take())?;
    state.save_part("player", player)?;
    crate::endbook::note_current_scene(state, pkg, now)?;
    Ok(pushes)
}

pub(crate) fn next_scene<'a>(pkg: &'a Package, choice: &str, seed: u64) -> RuleResult<Option<&'a str>> {
    let Some(branches) = crate::catalog::loaded(pkg)?.table("rogue_6.surprise")["branches"].get(choice) else { return Ok(None); };
    let scenes = branches.as_array().filter(|choices| !choices.is_empty())
        .or_internal("小八界分支不能为空")?;
    let mut rng = SeededRng::new(seed);
    Ok(Some(scenes[rng_below(&mut rng, scenes.len())].as_str().or_internal("小八界分支必须是场景 ID")?))
}
