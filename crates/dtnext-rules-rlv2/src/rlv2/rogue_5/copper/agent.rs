use super::*;
use crate::rlv2::buffs::View;
use std::sync::OnceLock;

const USED_DRAW: &[&str] = &["rlv2", "run", "agentDrawUsed"];
const AGENT_MENUS: &str = "rogue_5.agentMenus";

#[derive(Deserialize)]
struct WeightedChoice(String, usize);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Menu {
    scene: String,
    fixed: Vec<String>,
    once: String,
    extra: Vec<WeightedChoice>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Menus {
    menus: BTreeMap<String, Menu>,
    boxes: BTreeMap<String, Vec<WeightedChoice>>,
}

fn total(rows: &[WeightedChoice]) -> Option<usize> {
    let mut seen = BTreeSet::new();
    rows.iter().try_fold(0usize, |sum, WeightedChoice(id, w)| {
        if *w == 0 || id.is_empty() || !seen.insert(id.as_str()) { return None; }
        sum.checked_add(*w)
    }).filter(|n| *n > 0)
}

fn menu_data() -> RuleResult<&'static Menus> {
    static DATA: OnceLock<RuleResult<Menus>> = OnceLock::new();
    DATA.get_or_init(|| {
        let result: Menus = serde_json::from_value(catalog::table(AGENT_MENUS).clone())
            .map_err(|e| RuleError::internal(format!("代理人额外菜单格式无效：{e}")))?;
        RuleError::internal_if(result.menus.is_empty() || result.boxes.is_empty(), "代理人额外菜单缺少分组")?;
        for (entry, menu) in &result.menus {
            let mut choices = BTreeSet::new();
            let valid = !entry.is_empty() && !menu.scene.is_empty() && !menu.fixed.is_empty()
                && total(&menu.extra).is_some()
                && menu.fixed.iter().chain([&menu.once]).chain(menu.extra.iter().map(|e| &e.0))
                    .all(|id| !id.is_empty() && choices.insert(id.as_str()));
            RuleError::internal_if(!valid, "代理人自定义菜单的选项或权重无效")?;
        }
        RuleError::internal_if(result.boxes.iter().any(|(entry, options)| entry.is_empty() || total(options).is_none()),
            "代理人自定义宝盒的选项或权重无效")?;
        Ok(result)
    }).as_ref().map_err(Clone::clone)
}

pub(in crate::rlv2) fn validate_catalog() -> RuleResult {
    menu_data().map(|_| ())
}

fn weighted<'a>(rows: &'a [WeightedChoice], rng: &mut SeededRng) -> Option<&'a str> {
    let mut roll = rng_below(rng, total(rows)?);
    rows.iter().find_map(|WeightedChoice(id, weight)| {
        if roll < *weight { Some(id.as_str()) } else { roll -= *weight; None }
    })
}

pub(in crate::rlv2) fn grant_node_rewards(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    zone: i64,
    node: &str,
    node_type: i64,
    event: i64,
    now: i64,
) -> RuleResult {
    let sky = crate::rlv2::portal::is_sky_zone(current, zone);
    let (field, kind) = if sky {
        let Some(kind) = crate::rlv2::portal::sky_node_kind(current, zone, node) else { return Ok(()); };
        ("node_sky", Some(kind))
    } else {
        ("node", pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type))
    };
    let nonbattle = if sky {
        !matches!(kind, Some("ORIGIN" | "NONE" | "BATTLE" | "BATTLE_HARD") | None)
    } else {
        node_type != 0 && pkg.enum_value("enum__Torappu_RoguelikeEventType","BATTLES")
            .is_some_and(|battles| node_type & battles == 0)
    };
    let phase = "enterNode";
    let held = View::new(THEME).with_package(pkg).with_current(current).phase(phase);
    let mut rng = SeededRng::new(seed(now, THEME, &format!("agent-node|{event}")));
    let mut rewards = Vec::new();
    for buff in held.iter(phase, "node_into_reward") {
        let applies = buff.text(field).is_some_and(|masks| masks.split(',').map(str::trim).any(|mask| {
            kind == Some(mask) || match mask {
                "NOBAT" => nonbattle,
                "NOBAT_EXCLUDE_TRAIL_GATE" if sky => nonbattle && kind != Some("TRIAL_GATE"),
                _ => false,
            }
        }));
        if !applies { continue; }
        let (Some(id), Some(count)) = (buff.text("id"), buff.num("count")) else { continue; };
        let probability = buff.num("prob").unwrap_or(1.0);
        if count.is_finite() && count.fract() == 0.0 && count > 0.0 && count < i64::MAX as f64
            && (0.0..=1.0).contains(&probability) && rng_chance(&mut rng, probability)
        {
            rewards.push((id, count as i64));
        }
    }
    if rewards.is_empty() { return Ok(()); }

    // The first successful move owns these rewards; the caller commits fts and
    // the balances together. Projection and scene choice never grant them again.
    let mut player = current["player"].take();
    let mut stash_delta = 0i64;
    for (id, count) in rewards {
        if id == "rogue_5_stash_recruit_limit" {
            stash_delta = stash_delta.saturating_add(count);
        } else {
            RunRewards::new(pkg, THEME, detail, now).give(state, &mut player, current, &id, count)?;
        }
    }
    current["player"] = player;
    if stash_delta > 0 {
        let inventory = &mut current["inventory"];
        let old_limit = inventory["stashRecruitLimit"].clone();
        crate::rlv2::training_effects::adjust_stash(detail, inventory, stash_delta)?;
        if inventory["stashRecruitLimit"] != old_limit {
            state.set_value(&["rlv2", "current", "inventory", "stashRecruitLimit"], &inventory["stashRecruitLimit"])?;
        }
    }
    Ok(())
}

fn entry_choices(pkg: &Package, current: &Value, scene: &str) -> BTreeSet<String> {
    let phase = "scene";
    let buffs = View::new(THEME).with_package(pkg).with_current(current).phase(phase);
    buffs.iter(phase, "force_add_choice").filter_map(|buff| {
        buff.text("scene_ids")?.split(',').map(str::trim).any(|id| id == scene)
            .then(||buff.text("choice_id")).flatten()
            .filter(|id| !id.is_empty())
    }).collect()
}

fn add_option(scene: &mut Value, choice: &str, enabled: bool) {
    scene["choices"][choice] = json!(i64::from(enabled));
    if scene["choiceAdditional"].get(choice).is_none() {
        scene["choiceAdditional"][choice] = json!({"rewards": []});
    }
}

pub(in crate::rlv2) fn add_entry(pkg: &Package, detail: &Record<'_>, current: &Value,
    player: &Value, scene: &mut Value) -> RuleResult {
    let Some(scene_id) = scene["id"].as_str() else {return Ok(());};
    let additions = entry_choices(pkg, current, scene_id);
    if additions.is_empty() {return Ok(());}
    let profile = menu_data()?;
    for id in additions {
        if detail.dict_record("Choices", &id).is_none() {continue;}
        let enabled = (!profile.menus.contains_key(&id) || pkg.allows_custom_rlv2_rules())
            && scene_choice_available_id(current, player, detail, &id);
        add_option(scene, &id, enabled);
    }
    Ok(())
}

pub(in crate::rlv2) struct BoxOutcome {
    pub(in crate::rlv2) scene_id: String,
    choice_id: &'static str,
}

pub(in crate::rlv2) fn box_outcome(
    pkg: &Package,
    detail: &Record<'_>,
    choice: &str,
    event: &str,
    now: i64,
) -> RuleResult<Option<BoxOutcome>> {
    let Some(rows) = menu_data()?.boxes.get(choice) else {return Ok(None);};
    RuleError::reject_if(!pkg.allows_custom_rlv2_rules(), "当前原包未定义代理人宝盒的候选分组及权重")?;
    let is_random = detail.dict_record("Choices", choice).and_then(|r| r.i64("Type"))
        .and_then(|ty| pkg.enum_name("enum__Torappu_RoguelikeGameChoiceType",ty)) == Some("NEXT_PROB");
    RuleError::reject_if(!is_random, "当前内容包没有这个代理人随机宝盒")?;
    let mut target = None;
    for WeightedChoice(id, _) in rows {
        let next = detail.dict_record("Choices", id).and_then(|r| r.nonempty_str("NextSceneId"))
            .or_bad_request("当前内容包缺少代理人宝盒候选的下一场景")?;
        RuleError::reject_if(target.is_some_and(|previous|previous != next), "代理人宝盒候选不属于同一原包场景")?;
        target = Some(next);
    }
    let scene_id = target.filter(|id| detail.dict_record("ChoiceScenes", id).is_some())
        .or_bad_request("当前内容包缺少代理人宝盒结果场景")?;
    let mut rng = SeededRng::new(seed(now, THEME, &format!("agent-box|{event}")));
    let choice_id = weighted(rows, &mut rng).or_internal("代理人宝盒缺少有效自定义候选")?;
    Ok(Some(BoxOutcome {scene_id:scene_id.to_owned(),choice_id}))
}

pub(in crate::rlv2) fn project_box(scene: &mut Value, outcome: &BoxOutcome) {
    scene["choices"] = json!({});
    scene["choiceAdditional"] = json!({});
    add_option(scene, outcome.choice_id, true);
}

pub(super) fn record_draw(state: &mut PlayerState, choice: &str) -> RuleResult {
    if menu_data()?.menus.values().any(|menu| menu.once == choice) {
        RuleError::reject_if(crate::ext::ext_get_i64(state, USED_DRAW).is_some(), "本局已进行过代理人的投钱检定")?;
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
) -> RuleResult<Vec<String>> {
    let module = document(pkg, "Copper").or_internal("通宝内容缺失")?;
    let coins = records(&module, "CopperData");
    let bag = current["module"]["copper"]["bag"].as_object_mut().or_internal("界园钱盒缺失")?;
    let mut gained = Vec::with_capacity(bag.len());
    let mut lost = Vec::with_capacity(bag.len());
    for coin in bag.values_mut() {
        let id = random_coin(
            pkg,
            &coins,
            pool,
            coin["id"].str_or_empty(),
            rng,
        )
        .or_internal("代理人事件缺少通宝候选")?;
        lost.push(std::mem::replace(coin, coin_instance(pkg, &coins[id], id, now)));
        gained.push(id);
    }
    current["player"] = player.take();
    for item in &lost {
        coin_lost(state, pkg, &coins, current, item, now)?;
    }
    for &id in &gained {
        coin_gained(state, pkg, &coins[id], current, now, CoinReceipt::Added)?;
    }
    *player = current["player"].take();
    crate::rlv2::rogue_5_combat::update_copper_owned(pkg, current);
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
) -> RuleResult<bool> {
    let Some(menu) = menu_data()?.menus.get(choice) else {return Ok(false);};
    let origin = player["pending"][position]["content"]["scene"]["id"].str_or_empty();
    RuleError::reject_if(!entry_choices(pkg, current, origin).contains(choice), "当前没有代理人的额外选项")?;
    RuleError::reject_if(!pkg.allows_custom_rlv2_rules(), "当前原包未定义代理人额外菜单的候选分组及权重")?;
    RuleError::reject_if(detail.dict_record("ChoiceScenes",&menu.scene).is_none(),
        "当前内容包缺少代理人额外菜单场景")?;
    if menu.fixed.iter().chain([&menu.once]).chain(menu.extra.iter().map(|e| &e.0))
        .any(|id|detail.dict_record("Choices",id).is_none()) {
        return Err(RuleError::bad_request("当前内容包缺少代理人额外菜单选项"));
    }
    let mut rng = SeededRng::new(seed(now, THEME, &format!("agent|{event}")));
    let extra = weighted(&menu.extra, &mut rng).or_internal("代理人额外菜单缺少有效自定义候选")?;
    let mut scene = json!({
        "id": menu.scene,
        "choices": {}, "choiceAdditional": {}, "independent": false,
    });
    for id in menu.fixed.iter().map(String::as_str).chain([extra]) {
        add_option(&mut scene, id, scene_choice_available_id(current, player, detail, id));
    }
    if crate::ext::ext_get_i64(state, USED_DRAW).is_none() {
        add_option(&mut scene, &menu.once, scene_choice_available_id(current, player, detail, &menu.once));
    }
    let seq = next_event_index(state)?;
    let mut player = player.clone();
    player["pending"][position] = pending_event("SCENE", seq, json!({"scene": scene}));
    state.save_part("player", player)?;
    Ok(true)
}
