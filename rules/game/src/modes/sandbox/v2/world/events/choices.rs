use super::items::{award_ranges, choice_items, item_quantity};
use super::*;

pub(super) struct Selection<'a> {
    pub(super) dungeon: &'static str,
    pub(super) node: &'a str,
    pub(super) choice: &'a str,
    pub(super) index: usize,
    pub(super) instance: Value,
}

pub(super) fn selection<'a>(ctx: &Context<'_>, req: &'a Value) -> Result<Selection<'a>> {
    ensure_active(ctx)?;
    let dungeon = ctx.active_dungeon();
    let node = text(req, "nodeId")?;
    let event = text(req, "eventId")?;
    let choice = text(req, "choiceId")?;
    ensure!(
        number(&ctx.save[dungeon]["map"]["node"][node]["state"]) > 0,
        "sandbox event node is locked"
    );
    let (index, instance) = list(&ctx.save[dungeon]["event"]["node"][node])
        .iter()
        .enumerate()
        .find(|(_, row)| row["id"].as_str() == Some(event))
        .context("sandbox event is unavailable")?;
    let scene_id = instance["scene"]
        .as_str()
        .context("sandbox event has no current scene")?;
    let valid = list(&ctx.data["eventSceneData"][scene_id]["choiceIds"])
        .iter()
        .any(|id| id.as_str() == Some(choice));
    ensure!(valid, "sandbox event choice is unavailable in this scene");
    Ok(Selection {
        dungeon,
        node,
        choice,
        index,
        instance: instance.clone(),
    })
}

pub(in super::super::super) fn choose(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    let sel = selection(ctx, req)?;
    let choice = &ctx.data["eventChoiceData"][sel.choice];
    let kind = ctx.package.enum_text("enum__Torappu_SandboxV2EventChoiceType", &choice["type"]);
    ensure!(
        matches!(kind, Some("NEXT" | "LEAVE")),
        "sandbox choice requires an expedition"
    );
    let advances = kind == Some("NEXT");
    let action_cost = choice.config_count("costAction")?;
    let effects = choice_items(ctx, sel.choice, kind == Some("LEAVE"))
        .context("原始资源包未明确给出本选项的物资交换规则")?;
    let mut costs = BTreeMap::new();
    for row in effects.costs {
        let count = item_quantity(ctx, &row.id, row.min)?;
        let total = costs.entry(row.id).or_insert(0i64);
        *total = total.checked_add(count).context("sandbox event cost overflow")?;
    }
    if number(&ctx.save[sel.dungeon]["game"]["ap"]) < action_cost {
        return Ok(json!({"success":false,"items":[],"finish":false}));
    }
    for (id, count) in &costs {
        if economy::item_count(ctx, id)? < *count {
            return Ok(json!({"success":false,"items":[],"finish":false}));
        }
    }
    let items = award_ranges(ctx, &effects.rewards, sel.choice)?;
    for (id, count) in costs {
        economy::change_item(ctx, &id, -count)?;
    }
    spend_ap(ctx, sel.dungeon, action_cost)?;

    let next_scene = sel
        .choice
        .strip_prefix("choice_")
        .map(|id| format!("scene_{id}"))
        .filter(|id| ctx.data["eventSceneData"][id].is_object());
    let finish = next_scene.is_none();
    let completed_choice = advances
        && !sel.choice.contains("_leave")
        && next_scene.as_ref().is_none_or(|scene| {
            list(&ctx.data["eventSceneData"][scene]["choiceIds"])
                .iter()
                .filter_map(Value::as_str)
                .all(|choice| choice.contains("_leave"))
        });
    if let Some(scene) = next_scene {
        ctx.save[sel.dungeon]["event"]["node"][sel.node][sel.index]["scene"] = json!(scene);
    } else if !sel.choice.ends_with("_leave") {
        remove_event(ctx, &sel);
    }
    if completed_choice && ctx.ordinary_mode() {
        let event = &ctx.data["eventData"][sel.instance["id"].str_or_empty()];
        if ctx.package.enum_text("enum__Torappu_SandboxV2EventType", &event["type"]) == Some("EVENT") {
            if event["iconId"] == "mystery" {
                economy::record_achievement(ctx, "achieve_1_8", 1, 1);
            }
            economy::add_achievement(ctx, "achieve_3_14", 1, 20);
        }
    }
    if completed_choice && sel.dungeon == "main" {
        if let Some(id) = sel.instance["src"]["id"]
            .as_str()
            .filter(|id| !id.is_empty())
        {
            if !story::controls_choice(sel.choice) {
                complete_quest(ctx, id);
            }
        }
        if ctx.node_type(&ctx.save["main"]["map"]["node"][sel.node]) == Some("ENCOUNTER") {
            unlock_node(ctx, "main", sel.node)?;
        }
    }
    match sel.choice {
        "choice_beacon_1_1" => {
            super::super::reveal_random(ctx, sel.dungeon, sel.choice, 2)?;
        }
        "choice_forest_1_5" | "choice_bug_2_2" | "choice_pig_1_2" => {
            battle::trigger_raid(ctx, sel.dungeon, sel.node, sel.choice)?;
        }
        "choice_weather_1_1" => {
            let zone = ctx.save[sel.dungeon]["map"]["node"][sel.node]["zone"].clone();
            let nodes = ctx.save[sel.dungeon]["map"]["node"]
                .as_object_mut()
                .context("sandbox map nodes are missing")?;
            for node in nodes.values_mut().filter(|node| node["zone"] == zone) {
                let level = number(&node["weatherLv"]);
                node["weatherLv"] = json!((level - 1).max(0));
            }
        }
        _ => {}
    }
    let effect = match sel.choice {
        "choice_pray_1_1" => Some("event_effect_xbbird"),
        "choice_pray_2_1" => Some("event_effect_xbtor"),
        "choice_scan_1_1" => Some("event_effect_hiddenstone"),
        "choice_wounded_1_1" => Some("event_effect_xbmgbird"),
        "choice_wounded_2_1" => Some("event_effect_vegetation"),
        "choice_tribe_1_1" => Some("event_effect_rushdown"),
        "choice_tribe_1_2" => Some("event_effect_rushup"),
        _ => None,
    };
    if let Some(effect) = effect {
        add_effect(ctx, sel.dungeon, effect)?;
    }
    if sel.dungeon == "main" {
        story::choice(ctx, sel.choice)?;
    }
    Ok(json!({"success":true,"items":items,"finish":finish}))
}

fn add_effect(ctx: &mut Context<'_>, dungeon: &str, id: &str) -> Result<()> {
    let row = &ctx.data["eventEffectData"][id];
    let duration = number(&row["duration"]);
    let buff = row["buffId"]
        .as_str()
        .context("missing sandbox event effect")?;
    let effects = array_mut(&mut ctx.save[dungeon]["event"]["effect"]);
    if let Some(effect) = effects
        .iter_mut()
        .find(|effect| effect["id"].as_str() == Some(id))
    {
        effect["day"] = json!(duration);
    } else {
        let next = effects
            .iter()
            .map(|row| number(&row["instId"]))
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        effects.push(json!({"instId":next,"id":id,"day":duration}));
    }
    let runes = array_mut(&mut ctx.save["buff"]["rune"]["global"]);
    if !runes.iter().any(|rune| rune.as_str() == Some(buff)) {
        runes.push(json!(buff));
    }
    Ok(())
}

pub(super) fn advance_effects(ctx: &mut Context<'_>) {
    let mut finished = BTreeSet::new();
    let effects = array_mut(&mut ctx.save["main"]["event"]["effect"]);
    effects.retain_mut(|effect| {
        let day = number(&effect["day"]);
        if day > 1 {
            effect["day"] = json!(day - 1);
            true
        } else {
            if let Some(buff) = effect["id"]
                .as_str()
                .and_then(|id| ctx.data["eventEffectData"][id]["buffId"].as_str())
            {
                finished.insert(buff);
            }
            false
        }
    });
    array_mut(&mut ctx.save["buff"]["rune"]["global"])
        .retain(|rune| rune.as_str().is_none_or(|id| !finished.contains(id)));
}
