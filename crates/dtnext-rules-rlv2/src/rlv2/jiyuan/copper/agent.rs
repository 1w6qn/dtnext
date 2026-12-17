use super::*;

const BAND: &str = "rogue_5_band_24";
const USED_DRAW: &[&str] = &["rlv2", "run", "agentDrawUsed"];

pub(in crate::rlv2) fn grant_node_rewards(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    zone: i64,
    node: &str,
    event: i64,
    now: i64,
) -> Result<(), RuleError> {
    if !crate::rlv2::blackstream_mechanics::has_relic(current, BAND) {
        return Ok(());
    }
    let (field, mask) = if crate::rlv2::portal::is_sky_zone(current, zone) {
        match crate::rlv2::portal::sky_node_kind(current, zone, node) {
            Some("ORIGIN" | "BATTLE" | "BATTLE_HARD" | "TRIAL_GATE") | None => return Ok(()),
            Some(_) => ("node_sky", "NOBAT_EXCLUDE_TRAIL_GATE"),
        }
    } else {
        ("node", "NOBAT")
    };
    let Some(buffs) = relic_buffs(pkg, THEME, BAND) else {
        return Ok(());
    };

    let mut rng = SeededRng::new(seed(now, THEME, &format!("agent-node|{event}")));
    let mut player = current["player"].take();
    let mut stash_delta = 0;
    for buff in buffs.iter().filter(|buff| {
        buff.key == "node_into_reward" && buff.text(field).as_deref() == Some(mask)
    }) {
        let (Some(id), Some(count), Some(probability)) =
            (buff.text("id"), buff.num("count"), buff.num("prob"))
        else {
            continue;
        };
        let count = count as i64;
        if !rng_chance(&mut rng, probability) || count <= 0 {
            continue;
        }
        if id == "rogue_5_stash_recruit_limit" {
            stash_delta += count;
        } else {
            grant_reward_item(
                state,
                pkg,
                THEME,
                detail,
                &mut player,
                current,
                &json!({"id": id, "count": count}),
                now,
            )?;
        }
    }
    current["player"] = player;

    if stash_delta > 0 {
        let inventory = &mut current["inventory"];
        let old_limit = inventory["stashRecruitLimit"].clone();
        crate::rlv2::training_effects::adjust_stash(detail, inventory, stash_delta);
        if inventory["stashRecruitLimit"] != old_limit {
            state.set_value(
                &["rlv2", "current", "inventory", "stashRecruitLimit"],
                inventory["stashRecruitLimit"].clone(),
            )?;
        }
    }
    Ok(())
}

fn entry_choice(pkg: &Package, current: &Value, scene: &str) -> Option<String> {
    if !crate::rlv2::blackstream_mechanics::has_relic(current, BAND) {
        return None;
    }
    relic_buffs(pkg, THEME, BAND)?.iter().find_map(|buff| {
        if buff.key != "force_add_choice"
            || !buff.text("scene_ids")?.split(',').any(|id| id == scene)
        {
            return None;
        }
        buff.text("choice_id")
    })
}

fn add_option(scene: &mut Value, choice: &str, enabled: bool) {
    scene["choices"][choice] = json!(i64::from(enabled));
    scene["choiceAdditional"][choice] = json!({"rewards": []});
}

pub(in crate::rlv2) fn add_entry(pkg: &Package, current: &Value, scene: &mut Value) {
    let Some(choice) = scene["id"]
        .as_str()
        .and_then(|scene| entry_choice(pkg, current, scene))
    else {
        return;
    };
    add_option(scene, &choice, true);
}

pub(in crate::rlv2) fn project_box(scene: &mut Value, source: &str, event: &str, now: i64) {
    let (family, candidates): (&str, &[(u8, usize)]) = match source {
        "choice_ro5_spband_31" => (
            "spband",
            &[
                (52, 719),
                (59, 2123),
                (60, 4281),
                (61, 1644),
                (62, 1130),
                (63, 103),
            ],
        ),
        "choice_ro5_spband1_25" => (
            "spband1",
            &[
                (39, 719),
                (40, 2123),
                (41, 4281),
                (42, 1644),
                (43, 1130),
                (44, 103),
            ],
        ),
        "choice_ro5_spband_58" => ("spband", &[(64, 857), (65, 1857), (66, 5000), (67, 2286)]),
        _ => return,
    };
    let mut rng = SeededRng::new(seed(now, THEME, &format!("agent-box|{event}")));
    let mut roll = rng_below(&mut rng, 10000);
    let option = candidates.iter().find_map(|&(option, weight)| {
        if roll < weight {
            Some(option)
        } else {
            roll -= weight;
            None
        }
    });
    if let Some(option) = option {
        scene["choices"] = json!({});
        scene["choiceAdditional"] = json!({});
        add_option(scene, &format!("choice_ro5_{family}_{option}"), true);
    }
}

pub(super) fn draw_choice(choice: &str) -> bool {
    matches!(choice, "choice_ro5_spband_48" | "choice_ro5_spband1_36")
}

pub(super) fn record_draw(state: &mut PlayerState, choice: &str) -> Result<(), RuleError> {
    if draw_choice(choice) {
        if crate::ext::ext_get_i64(state, USED_DRAW).is_some() {
            return Err(RuleError::bad_request("本局已进行过代理人的投钱检定"));
        }
        crate::ext::ext_set_i64(state, USED_DRAW, 1)?;
    }
    Ok(())
}

pub(super) fn reroll_coins(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    pool: &str,
    rng: &mut SeededRng,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    let module = document(pkg, "Copper").ok_or_else(|| RuleError::internal("通宝内容缺失"))?;
    let coins = records(&module, "CopperData");
    let bag = current["module"]["copper"]["bag"]
        .as_object_mut()
        .ok_or_else(|| RuleError::internal("界园钱盒缺失"))?;
    let mut gained = Vec::with_capacity(bag.len());
    let mut lost = Vec::with_capacity(bag.len());
    for coin in bag.values_mut() {
        let id = random_coin(
            pkg,
            &coins,
            pool,
            coin["id"].as_str().unwrap_or_default(),
            rng,
        )
        .ok_or_else(|| RuleError::internal("代理人事件缺少通宝候选"))?;
        lost.push(std::mem::replace(coin, coin_instance(pkg, &coins[id], id, now)));
        gained.push(id);
    }
    current["player"] = player.take();
    for item in &lost {
        coin_lost(state, pkg, &coins, current, item, now)?;
    }
    for id in &gained {
        coin_gained(state, pkg, &coins, current, id, now)?;
    }
    *player = current["player"].take();
    crate::rlv2::jiyuan_combat::update_copper_owned(pkg, current);
    Ok(gained.into_iter().map(str::to_owned).collect())
}

pub(in crate::rlv2) fn jump(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    choice: &str,
    position: usize,
    event: &str,
    now: i64,
) -> Result<bool, RuleError> {
    let (family, draw, pool): (&str, usize, &[u8]) = match choice {
        "choice_ro5_toband1_1" => (
            "spband",
            48,
            &[
                3, 4, 5, 6, 7, 8, 9, 9, 26, 27, 31, 32, 33, 34, 35, 39, 40, 43, 53, 56, 58,
            ],
        ),
        "choice_ro5_toband1_2" => (
            "spband1",
            36,
            &[3, 4, 5, 6, 7, 8, 8, 23, 25, 26, 27, 28, 29, 33],
        ),
        _ => return Ok(false),
    };
    let origin = player["pending"][position]["content"]["scene"]["id"]
        .as_str()
        .unwrap_or_default();
    if entry_choice(pkg, current, origin).as_deref() != Some(choice) {
        return Err(RuleError::bad_request("当前没有代理人的额外选项"));
    }
    let mut rng = SeededRng::new(seed(now, THEME, &format!("agent|{event}")));
    let extra = usize::from(pool[rng_below(&mut rng, pool.len())]);
    let mut scene = json!({
        "id": format!("scene_ro5_{family}_enter"),
        "choices": {}, "choiceAdditional": {}, "independent": false,
    });
    for index in [1, 2, extra] {
        let id = format!("choice_ro5_{family}_{index}");
        add_option(
            &mut scene,
            &id,
            scene_choice_available_id(current, player, detail, &id),
        );
    }
    if crate::ext::ext_get_i64(state, USED_DRAW).is_none() {
        add_option(&mut scene, &format!("choice_ro5_{family}_{draw}"), true);
    }
    let seq = next_event_index(state)?;
    let mut player = player.clone();
    player["pending"][position] = pending_event("SCENE", seq + 1, json!({"scene": scene}));
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(true)
}
