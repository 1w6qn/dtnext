use super::choices::{advance_effects, selection};
use super::items::{award_ranges, expedition_items, item_quantity};
use super::quests::refresh_events;
use super::*;

pub(in super::super::super) fn start_mission(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    let sel = selection(ctx, req)?;
    ensure!(
        sel.dungeon == "main",
        "expeditions require the main sandbox map"
    );
    let choice = &ctx.data["eventChoiceData"][sel.choice];
    let id = choice["expeditionId"]
        .as_str()
        .context("sandbox event choice has no expedition")?;
    let expedition = &ctx.data["expeditionData"][id];
    let field = |key: &str| expedition[key].as_i64().with_context(|| format!("派遣配置 {id}.{key} 无效"));
    expedition_items(ctx, expedition, list(&ctx.save["mission"]["squad"]).len())
        .context("原始资源包未明确给出本次派遣的物资奖励")?;
    let chars = req["charList"]
        .as_array()
        .context("missing expedition operators")?;
    ensure!(
        !chars.is_empty() && chars.len() as i64 == field("charCnt")?,
        "invalid expedition operator count"
    );
    let need_elite = field("minEliteRank")?;
    let professions = field("profession")?;
    let busy: BTreeSet<i64> = list(&ctx.save["mission"]["squad"])
        .iter()
        .flat_map(|row| list(&row["char"]))
        .chain(list(&ctx.save["supply"]["char"]))
        .chain(list(&ctx.save["troop"]["usedChar"]))
        .filter_map(Value::as_i64)
        .collect();
    let mut seen = BTreeSet::new();
    for entry in chars {
        let inst_id = entry
            .as_i64()
            .filter(|id| *id > 0)
            .context("invalid expedition operator")?;
        ensure!(
            seen.insert(inst_id) && !busy.contains(&inst_id),
            "expedition operator is unavailable"
        );
        let operator = ctx
            .player
            .get(&["troop", "chars", &inst_id.to_string()])
            .context("expedition operator is not owned")?;
        ensure!(
            number(&operator["evolvePhase"]) >= need_elite,
            "expedition operator promotion is insufficient"
        );
        if professions > 0 {
            let char_id = operator["charId"]
                .as_str()
                .context("invalid expedition operator record")?;
            let char_data = ctx
                .package
                .character(char_id)
                .context("missing expedition operator content")?;
            let profession = char_data.enum_value("Profession").context("派遣干员职业无效")?;
            ensure!(
                professions & profession != 0,
                "expedition operator profession does not qualify"
            );
        }
    }
    let action_cost = field("costAction")?;
    let duration = field("duration")?;
    let stamina = ctx.data["basicConst"]["staminaItemId"]
        .as_str()
        .context("sandbox stamina item is missing")?;
    let stamina_cost = item_quantity(ctx, stamina, field("costDrink")?)?;
    ensure!(
        duration > 0 && stamina_cost >= 0,
        "invalid sandbox expedition costs or duration"
    );
    spend_ap(ctx, sel.dungeon, action_cost)?;
    economy::change_item(ctx, stamina, -stamina_cost)?;
    array_mut(&mut ctx.save["mission"]["squad"]).push(json!({"id":id,"day":duration,"char":chars}));
    ctx.save[sel.dungeon]["event"]["node"][sel.node][sel.index]["scene"] =
        json!("scene_missionleave_enter");
    if ctx.node_type(&ctx.save["main"]["map"]["node"][sel.node]) == Some("EXPEDITION") {
        unlock_node(ctx, "main", sel.node)?;
    }
    Ok(json!({"finish":false}))
}

pub(in super::super) fn advance(ctx: &mut Context<'_>, from_day: i64, assessment: bool) -> Result<Value> {
    advance_effects(ctx);
    let mission = settle_expeditions(ctx, false)?;
    if ctx.ordinary_mode() {
        story::next_day(ctx)?;
        for row in array_mut(&mut ctx.save["quest"]["pending"]) {
            if matches!(
                row["id"].as_str(),
                Some("cave_hp_recovery4" | "cave_hp_recovery5")
            ) {
                row["progress"][0][0] = json!(from_day);
            }
        }
        if assessment && ctx.topic == "sandbox_1" {
            refresh_events(ctx, from_day)?;
        }
        refresh_rift_offers(ctx)?;
    }
    Ok(mission)
}

pub(in crate::modes::sandbox::v2) fn settle_expeditions(ctx: &mut Context<'_>, recall: bool) -> Result<Value> {
    let mut rewards: BTreeMap<String, i64> = BTreeMap::new();
    let mut returned = Vec::new();
    let mut remaining = Vec::new();
    let squads = std::mem::take(array_mut(&mut ctx.save["mission"]["squad"]));
    for (slot, mut squad) in squads.into_iter().enumerate() {
        let days = number(&squad["day"]);
        if !recall && days > 1 {
            squad["day"] = json!(days - 1);
            remaining.push(squad);
            continue;
        }
        if let Some(id) = squad["id"].as_str() {
            // Do not finish historical orders that can no longer be settled from the loaded package.
            let Some(items) = expedition_items(ctx, &ctx.data["expeditionData"][id], slot) else {
                ensure!(!recall, "缺少险途召回远征队 {id} 的带回物资配置");
                remaining.push(squad);
                continue;
            };
            let quantities = award_ranges(ctx, &items, id)?;
            for row in quantities {
                if let Some(item) = row["id"].as_str() {
                    let count = number(&row["count"]);
                    *rewards.entry(item.to_owned()).or_default() += count;
                    if id.contains("_m2_") {
                        let achievement = match item {
                            "sandbox_1_wood" => Some("achieve_3_18"),
                            "sandbox_1_stone" => Some("achieve_3_19"),
                            "sandbox_1_iron" => Some("achieve_3_20"),
                            _ => None,
                        };
                        if let Some(id) = achievement {
                            economy::add_achievement(ctx, id, count, 100);
                        }
                    }
                }
            }
        }
        returned.push(squad["char"].clone());
    }
    ctx.save["mission"]["squad"] = json!(remaining);

    if returned.is_empty() {
        return Ok(Value::Null);
    }
    let items: Vec<_> = rewards
        .into_iter()
        .map(|(id, count)| json!({"id":id,"count":count}))
        .collect();
    Ok(json!({"squad":returned,"reward":items}))
}
