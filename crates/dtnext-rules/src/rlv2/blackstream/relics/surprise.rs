//! 小八界的地图外奇遇。内容包提供选项与结果幕，未提供概率表。
use super::*;

pub(in crate::rlv2) fn roll(now: i64, zone: i64, origin: &str, instance: &str) -> bool {
    const APPROX_ONE_IN: usize = 1_000;
    (1000..=1003).contains(&zone)
        && rng_below(
            &mut SeededRng::new(seed(
                now,
                THEME,
                &format!("quiet-room|{zone}|{origin}|{instance}"),
            )),
            APPROX_ONE_IN,
        ) == 0
}

pub(in crate::rlv2) fn enter(
    state: &mut PlayerState,
    pkg: &Package,
    mut current: Value,
    instance: &str,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
    let seq = next_event_index(state)?;
    let mut player = current["player"].take();
    let mut event = crate::rlv2::choice::chain_scene_event(
        &detail,
        &current,
        &player,
        "",
        "scene_ro6_surprise_enter",
        seq,
    );
    if crate::rlv2::blackstream_mechanics::has_relic(&current, SOURCE_KEY) {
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
    state.set_value(&["rlv2", "current", "module"], current["module"].take())?;
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].take(),
    )?;
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(pushes)
}

pub(in crate::rlv2) fn next_scene(choice: &str, now: i64, event: &str) -> Option<&'static str> {
    let scenes: &[_] = match choice {
        "choice_ro6_surprise_5" => &[
            "scene_ro6_surprise_2",
            "scene_ro6_surprise_3",
            "scene_ro6_surprise_4",
        ],
        "choice_ro6_surprise_6" => &["scene_ro6_surprise_6", "scene_ro6_surprise_7"],
        "choice_ro6_surprise_9" => &["scene_ro6_surprise_7", "scene_ro6_surprise_10"],
        "choice_ro6_surprise_11" => &["scene_ro6_surprise_6", "scene_ro6_surprise_10"],
        _ => return None,
    };
    let mut rng = SeededRng::new(seed(now, THEME, &format!("quiet-room|{event}|{choice}")));
    Some(scenes[rng_below(&mut rng, scenes.len())])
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
