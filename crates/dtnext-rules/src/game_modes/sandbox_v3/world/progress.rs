use super::*;

#[path = "base_quests.rs"]
mod base_quests;

pub(super) fn unlock_map(ctx: &mut Context<'_>, node_id: &str, success: bool) -> Result<()> {
    let state = &mut ctx.save["map"]["node"][node_id]["state"];
    *state = json!(number(state).max(if success { 2 } else { 1 }));
    Ok(())
}

fn open_map(save: &mut Value, data: &Value) -> Result<()> {
    for (id, node) in rows(&data["mainMapData"]["nodes"])? {
        let before = node["frontNodeId"].as_str().unwrap_or_default();
        let zone = string(node, "zoneId")?;
        let chapter = match id.rsplit('_').next() {
            Some("06") => Some("mainline1"),
            Some("11") => Some("mainline2"),
            Some("16") => Some("mainline3"),
            _ => None,
        };
        let chapter_open =
            chapter.is_none_or(|key| list(&save["quest"]["complete"]).contains(&json!(key)));
        if chapter_open && (before.is_empty() || number(&save["map"]["node"][before]["state"]) >= 2)
        {
            unlock_node(save, id, zone);
        }
    }
    Ok(())
}

pub(super) fn update_quests(save: &mut Value, data: &Value, private: &Value) -> Result<Vec<String>> {
    let mut quests: Vec<_> = rows(&data["questData"])?.values().collect();
    quests.sort_by_key(|row| number(&row["sortId"]));
    let home = string(&data["gameConst"], "basementNodeId")?;
    let base = number(&save["base"]["level"]);
    let mut next = BTreeMap::new();
    let mut completed = BTreeMap::new();
    let old = list(&save["quest"]["pending"]).to_vec();
    let mut finished = Vec::new();
    if let Some(nodes) = save["npc"]["normal"].as_object_mut() {
        let managed: std::collections::BTreeSet<_> = quests
            .iter()
            .filter_map(|row| row["questId"].as_str())
            .map(quest_npc)
            .collect();
        for entries in nodes.values_mut().filter_map(Value::as_array_mut) {
            entries.retain(|entry| entry["id"].as_str().is_none_or(|id| !managed.contains(id)));
        }
    }
    for row in quests {
        let id = string(row, "questId")?;
        let line = string(row, "questLine")?;
        if list(&save["quest"]["complete"]).contains(&json!(line)) {
            continue;
        }
        let Some(node) = row["questRouteParam"].as_str() else {
            continue;
        };
        if next.contains_key(line) {
            continue;
        }
        let done = if node != home {
            number(&save["map"]["node"][node]["state"]) >= 2
        } else if let Some(target) = quest_base_level(id) {
            base >= target
        } else {
            match id {
                "mainline1_3a" => flag(&private["questDialogs"]["mainline1_3a"]),
                "mainline1_avg" | "mainline1_6" => flag(&private["questDialogs"]["mainline1_6"]),
                "mainline2_avg" | "mainline2_7" => flag(&private["questDialogs"]["mainline2_7"]),
                "mainline3_avg" | "mainline3_7" => flag(&private["questDialogs"]["mainline3_7"]),
                "mainline4_avg" | "mainline4_7" => flag(&private["questDialogs"]["mainline4_7"]),
                "xb2smy_avg" | "xb2amy_avg" => flag(&private["questDialogs"][id]),
                _ => false,
            }
        };
        completed.insert(line, done);
        if done && old.iter().any(|row| row["id"] == id && number(&row["state"]) == 0) {
            finished.push(id.to_owned());
        }
        if !done {
            next.insert(line, (id, node));
        }
    }
    for (line, done) in completed {
        if done && !next.contains_key(line) {
            add_unique(&mut save["quest"]["complete"], json!(line))?;
            let archive = match line {
                "mainline1" => "story_1",
                "mainline2" => "story_2",
                "mainline3" => "story_3",
                "mainline4" => "story_4",
                "sideline_xb2smy" => "story_5",
                "sideline_xb2tex" => "story_6",
                "sideline_xb2amy" => "story_7",
                _ => "",
            };
            if data["archiveQuestData"].get(archive).is_some() {
                add_unique(&mut save["collect"]["complete"]["quest"], json!(archive))?;
            }
        }
    }
    let mut pending = base_quests::update(save, data, old)?;
    for (line, (id, node)) in next {
        if node != home && save["map"]["node"][node].is_null() {
            continue;
        }
        let level = quest_base_level(id);
        let progress = level.map_or_else(
            || json!([[0, 1]]),
            |level| json!([[1, 1], [base.min(level), level]]),
        );
        pending.push(json!({"id": id, "state": 0, "progress": progress}));
        let npc_id = quest_npc(id);
        let npc = &data["npcData"][&npc_id];
        if !npc.is_object() {
            continue;
        }
        let inst_id = npc["sortId"].clone();
        if node == home
            && list(&save["npc"]["base"]["trap"])
                .iter()
                .any(|row| row["id"] == npc_id)
        {
            continue;
        }
        let dialogs: Vec<_> = npc["dialogIds"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(id, _)| id.parse::<i64>().ok())
            .collect();
        if save["npc"]["normal"][node].is_null() {
            save["npc"]["normal"][node] = json!([]);
        }
        add_unique(
            &mut save["npc"]["normal"][node],
            json!({
                "id": npc_id, "instId": inst_id, "enable": true,
                "badge": data["questLineData"][line]["questLineBadgeType"], "dialog": dialogs,
            }),
        )?;
    }
    pending.sort_by_key(|entry| {
        let key = entry["id"]
            .as_str()
            .and_then(|id| data["questData"][id]["sortId"].as_i64())
            .unwrap_or_default();
        (
            data["questData"][entry["id"].as_str().unwrap_or_default()]["questRouteParam"]
                .is_string(),
            key,
        )
    });
    save["quest"]["pending"] = json!(pending);
    for (id, track) in rows(&data["archiveMusicUnlockData"])? {
        if track["unlockCondDesc"].is_null() {
            add_unique(&mut save["collect"]["complete"]["music"], json!(id))?;
        }
    }
    Ok(finished)
}

fn quest_base_level(id: &str) -> Option<i64> {
    match id {
        "mainline1_4a" => Some(4),
        "mainline2_5" => Some(6),
        "mainline3_5" => Some(8),
        "mainline4_5" => Some(10),
        _ => None,
    }
}

fn quest_dialog(id: &str) -> &str {
    match id {
        "mainline1_avg" => "mainline1_6",
        "mainline2_avg" => "mainline2_7",
        "mainline3_avg" => "mainline3_7",
        "mainline4_avg" => "mainline4_7",
        id => id,
    }
}

fn quest_npc(id: &str) -> String {
    let dialog = quest_dialog(id);
    if let Some(chapter) = dialog.strip_prefix("mainline") {
        return format!("npc_main{chapter}");
    }
    match dialog {
        "sideline_xb2smy_1" => "npc_xb2smy".to_owned(),
        "sideline_xb2smy_2" => "npc_xb2smy2".to_owned(),
        "sideline_xb2tex_1" => "npc_branch2_1".to_owned(),
        "sideline_xb2tex_2" => "npc_branch2_2".to_owned(),
        "sideline_xb2amy_1" => "npc_branch3_1".to_owned(),
        "sideline_xb2amy_2" => "npc_branch3_2".to_owned(),
        "xb2smy_avg" => "basenpc_xb2smy".to_owned(),
        "xb2amy_avg" => "basenpc_xb2amy".to_owned(),
        _ => format!("npc_{dialog}"),
    }
}

fn dungeon(ctx: &mut Context<'_>) -> Result<()> {
    let (_, stage) = super::super::stage(ctx)?;
    let stage_id = string(stage, "stageId")?;
    if !ctx.data["exploreStageData"][stage_id].is_object() {
        return Ok(());
    }
    let id = string(&ctx.save["current"]["game"], "difficultyId")?.to_owned();
    ctx.save["dungeon"]["difficulty"][&id]["state"] = json!(2);
    let level = number(&ctx.data["exploreStageDifficultyData"][&id]["difficultyLevel"]).to_string();
    let count = number(&ctx.private["dungeonClears"][&level]);
    ctx.private["dungeonClears"][&level] = json!(count.saturating_add(1));
    unlock_difficulty(ctx)
}

fn unlock_difficulty(ctx: &mut Context<'_>) -> Result<()> {
    let rows = rows(&ctx.data["exploreStageDifficultyData"])?;
    for (id, row) in rows {
        let level = number(&row["difficultyLevel"]);
        if level == 0 {
            continue;
        }
        let prev = rows
            .iter()
            .find(|(_, row)| number(&row["difficultyLevel"]) == level - 1)
            .map(|(id, _)| id.as_str())
            .unwrap_or("");
        let passed = number(&ctx.save["dungeon"]["difficulty"][prev]["state"]) >= 2;
        let zone_rank = match level {
            1 | 2 => 3,
            3 => 4,
            _ => 5,
        };
        let region = ctx.data["mainMapData"]["zones"]
            .as_object()
            .into_iter()
            .flatten()
            .any(|(id, data)| {
                number(&data["sortId"]) == zone_rank && ctx.save["map"]["zone"][id].is_object()
            });
        let unlock = passed && region;
        let record = &mut ctx.save["dungeon"]["difficulty"][id];
        if number(&record["state"]) == 0 && unlock {
            record["state"] = json!(1);
        }
        if !list(&row["unlockCondDescList"]).is_empty() {
            record["cond"] = json!([passed, region]);
        }
    }
    Ok(())
}

pub(super) fn pass_difficulty(ctx: &mut Context<'_>) -> Result<()> {
    dungeon(ctx)
}

pub(in crate::game_modes::sandbox_v3) fn record_achievement(
    ctx: &mut Context<'_>,
    id: &str,
    progress: i64,
    target: i64,
) -> Result<()> {
    update_achievement(&mut ctx.save, ctx.data, id, progress, target)
}

pub(in crate::game_modes::sandbox_v3) fn record_zone_achievements(
    save: &mut Value,
    data: &Value,
) -> Result<()> {
    for index in 1..=4 {
        let opened = save["map"]["zone"][format!("z_2_{index}")].is_object();
        update_achievement(
            save,
            data,
            &format!("achieve_3_{index}"),
            i64::from(opened),
            1,
        )?;
    }
    Ok(())
}

fn update_achievement(
    save: &mut Value,
    data: &Value,
    id: &str,
    progress: i64,
    target: i64,
) -> Result<()> {
    if !data["achievementData"][id].is_object()
        || list(&save["collect"]["complete"]["achievement"]).contains(&json!(id))
    {
        return Ok(());
    }
    let pending = &mut save["collect"]["pending"]["achievement"];
    let progress = progress.max(number(&pending[id][0])).max(0);
    if progress >= target {
        pending
            .as_object_mut()
            .context("成就存档结构损坏")?
            .remove(id);
        add_unique(&mut save["collect"]["complete"]["achievement"], json!(id))?;
    } else {
        pending[id] = json!([progress, target]);
    }
    Ok(())
}

fn accumulate(ctx: &mut Context<'_>, id: &str, delta: i64, target: i64) -> Result<()> {
    let current = number(&ctx.save["collect"]["pending"]["achievement"][id][0]);
    record_achievement(ctx, id, current.saturating_add(delta.max(0)), target)
}

pub(in crate::game_modes::sandbox_v3) fn record_battle_statistics(
    ctx: &mut Context<'_>,
    stats: &Value,
) -> Result<()> {
    if let Some(kills) = stats["bossKill"].as_object() {
        let played = list(&ctx.data["gameConst"]["neutralBossEnemyId"])
            .iter()
            .filter_map(Value::as_str)
            .any(|id| kills.get(id).is_some_and(|count| number(count) > 0));
        if played {
            unlock_music(ctx, "music_sandbox_v3_5")?;
        }
    }
    let animals = number(&stats["musbeastKill"]).clamp(0, i32::MAX.into());
    let gained = &stats["gainItem"];
    let flax = format!("{}_flax", ctx.topic);
    for (id, delta) in [
        ("band_nomadic", animals),
        (
            "band_tailor",
            number(&gained[&flax]).clamp(0, i32::MAX.into()),
        ),
    ] {
        let band = &mut ctx.save["band"][id];
        if !band.is_object() || number(&band["level"]) > 0 {
            continue;
        }
        let value = number(&band["cond"][0]).saturating_add(delta).min(100);
        band["cond"] = json!([value, 100]);
        if value == 100 {
            band["level"] = json!(1);
        }
    }
    effects::refresh_band_levels(ctx);
    if ctx.save["current"]["game"]["difficultyId"]
        .as_str()
        .is_none_or(str::is_empty)
    {
        return Ok(());
    }
    for (index, (item, target)) in [
        ("fiber", 10),
        ("leather", 10),
        ("binder", 10),
        ("protein", 10),
        ("rice", 30),
        ("fabric", 30),
        ("animalKills", 20),
    ]
    .into_iter()
    .enumerate()
    {
        let amount = if item == "animalKills" {
            animals
        } else {
            number(&gained[format!("{}_{item}", ctx.topic)]).clamp(0, i32::MAX.into())
        };
        let count = number(&ctx.private["runStats"][item]).saturating_add(amount);
        ctx.private["runStats"][item] = json!(count);
        record_achievement(
            ctx,
            &format!("achieve_3_{}", index + 16),
            i64::from(count >= target),
            1,
        )?;
    }
    Ok(())
}

pub(in crate::game_modes::sandbox_v3) fn refresh_progress(
    ctx: &mut Context<'_>,
    action: Action,
    before: &Value,
    before_private: &Value,
) -> Result<Vec<String>> {
    refresh_music(ctx, action)?;
    let mut completed_quests = Vec::new();
    if action == Action::HomeSave {
        let pending = list(&ctx.save["quest"]["pending"]);
        for entry in pending {
            let id = entry["id"].as_str().unwrap_or_default();
            let npc = quest_npc(id);
            let dialog_id = quest_dialog(id);
            if flag(&ctx.private["homeNpc"][&npc]["isFinished"])
                || flag(&ctx.private["homeNpc"][&npc])
            {
                ctx.private["questDialogs"][dialog_id] = json!(true);
            }
        }
    }
    if matches!(
        action,
        Action::HomeEnter | Action::HomeSave | Action::HomeUpgrade | Action::SettleGame
    ) {
        open_map(&mut ctx.save, ctx.data)?;
        completed_quests.extend(update_quests(&mut ctx.save, ctx.data, &ctx.private)?);
        open_map(&mut ctx.save, ctx.data)?;
        completed_quests.extend(update_quests(&mut ctx.save, ctx.data, &ctx.private)?);
        unlock_difficulty(ctx)?;
        economy::sync_base(ctx)?;
    }

    let base = number(&ctx.save["base"]["level"]);
    let count = |value: &Value| list(value).len() as i64;
    let cookbook = count(&ctx.save["inventory"]["cookbook"]);
    let tech = count(&ctx.save["tech"]["unlock"]);
    let base_debris = count(&ctx.save["base"]["debris"]);
    let base_score = number(&ctx.save["base"]["score"]);
    let electric = number(&ctx.private["electricPower"]);
    let base_npc =
        count(&ctx.save["npc"]["base"]["trap"]) + count(&ctx.save["npc"]["base"]["enemy"]);
    let band_count = ctx.save["band"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, band)| number(&band["level"]) > 0)
        .count() as i64;
    for (id, value, target) in [
        ("achieve_2_1", base, 8),
        ("achieve_2_2", base, 12),
        ("achieve_2_3", electric, 4000),
        ("achieve_2_4", base_score, 15000),
        ("achieve_2_6", base_debris, 20),
        ("achieve_2_7", base_npc, 5),
        ("achieve_2_12", cookbook, 15),
        (
            "achieve_2_13",
            cookbook,
            ctx.data["cookbookData"]
                .as_object()
                .map_or(21, |map| map.len() as i64),
        ),
        (
            "achieve_2_14",
            tech,
            ctx.data["developmentData"]
                .as_object()
                .map_or(57, |map| map.len() as i64),
        ),
        ("achieve_3_25", band_count, 6),
    ] {
        record_achievement(ctx, id, value, target)?;
    }
    for (index, line) in [
        "mainline1",
        "mainline2",
        "mainline3",
        "mainline4",
        "sideline_xb2smy",
        "sideline_xb2tex",
        "sideline_xb2amy",
    ]
    .into_iter()
    .enumerate()
    {
        let complete = list(&ctx.save["quest"]["complete"]).contains(&json!(line));
        let wonder = index >= 4
            || list(&ctx.save["base"]["wonder"]).contains(&json!(format!("wonder_{}", index + 1)));
        record_achievement(
            ctx,
            &format!("achieve_1_{}", index + 1),
            i64::from(complete && wonder),
            1,
        )?;
    }
    record_zone_achievements(&mut ctx.save, ctx.data)?;
    for (index, difficulty) in [0, 3, 5].into_iter().enumerate() {
        let pass =
            number(&ctx.save["dungeon"]["difficulty"][format!("difficulty_{difficulty}")]["state"])
                >= 2;
        record_achievement(ctx, &format!("achieve_3_{}", index + 5), i64::from(pass), 1)?;
    }
    if matches!(action, Action::InitRecruit | Action::DailyRecruit) {
        let before = count(&before["current"]["troop"]["slots"]);
        let after = count(&ctx.save["current"]["troop"]["slots"]);
        accumulate(ctx, "achieve_3_10", after - before, 30)?;
    }
    if action == Action::HomeSave {
        let buildings = |save: &Value| {
            save["base"]["building"]
                .as_object()
                .into_iter()
                .flatten()
                .flat_map(|(id, entries)| {
                    list(entries)
                        .iter()
                        .map(move |entry| (id.clone(), entry["pos"].to_string()))
                })
                .collect::<std::collections::BTreeSet<_>>()
        };
        let placed = buildings(&ctx.save).difference(&buildings(before)).count() as i64;
        accumulate(ctx, "achieve_2_5", placed, 30)?;
    }
    let components = string(&ctx.data["gameConst"], "basementGoldItemId")?;
    let before_components = number(&before["inventory"]["coin"][components]);
    let after_components = number(&ctx.save["inventory"]["coin"][components]);
    if action == Action::ProductionHarvest {
        let produced = after_components - before_components;
        record_achievement(ctx, "achieve_2_8", i64::from(produced > 0), 1)?;
        accumulate(ctx, "achieve_2_9", produced, 10000)?;
    }
    if action == Action::ChangeDefend {
        let grade = recruit::total_defend_grade(ctx)?;
        record_achievement(ctx, "achieve_2_11", grade, 120)?;
    }
    if matches!(
        action,
        Action::HomeSave | Action::HomeUpgrade | Action::HomeShopBuy
    ) {
        accumulate(
            ctx,
            "achieve_2_10",
            before_components - after_components,
            10000,
        )?;
    }
    if matches!(
        action,
        Action::ChooseBand | Action::BattleFinish | Action::ShopBuy
    ) {
        let before_bag = &before["current"]["bag"];
        let after_bag = &ctx.save["current"]["bag"];
        let gained = |key: &str| {
            list(&after_bag[key])
                .iter()
                .filter(|id| !list(&before_bag[key]).contains(id))
                .count() as i64
        };
        let relics = gained("relic");
        let recipes = gained("recipe");
        accumulate(ctx, "achieve_3_11", relics, 20)?;
        accumulate(ctx, "achieve_3_12", recipes, 20)?;
    }
    if matches!(
        action,
        Action::ShopBuy | Action::ShopRefresh | Action::ShopBuyRecruit
    ) {
        let gold = string(&ctx.data["gameConst"], "giveUpRewardItemId")?;
        let spent = number(&before["current"]["bag"]["coin"][gold])
            - number(&ctx.save["current"]["bag"]["coin"][gold]);
        accumulate(ctx, "achieve_3_27", spent, 1000)?;
    }
    if action == Action::BattleFinish {
        let current = &ctx.save["current"];
        let saved = &current["save"];
        let previous_save = &before["current"]["save"];
        let tasks = number(&ctx.private["taskCount"]) - number(&before_private["taskCount"]);
        let bosses = number(&ctx.private["bossCount"]) - number(&before_private["bossCount"]);
        let elite = number(&saved["enemyDeathCountByLevel"]["1"])
            - number(&previous_save["enemyDeathCountByLevel"]["1"]);
        let power = number(&current["game"]["power"]) - number(&before["current"]["game"]["power"]);
        let aesth = number(&current["game"]["aesth"]) - number(&before["current"]["game"]["aesth"]);
        let pros = number(&current["game"]["pros"]) - number(&before["current"]["game"]["pros"]);
        let dungeon = current["game"]["difficultyId"]
            .as_str()
            .filter(|id| !id.is_empty());
        if let Some(id) = dungeon {
            let level = number(&ctx.data["exploreStageDifficultyData"][id]["difficultyLevel"]);
            if bosses > 0 {
                let key = level.to_string();
                let count = number(&ctx.private["dungeonBossKills"][&key]);
                ctx.private["dungeonBossKills"][&key] = json!(count.saturating_add(bosses));
            }
            let pros = number(&current["game"]["pros"]);
            let aesth = number(&current["game"]["aesth"]);
            record_achievement(ctx, "achieve_3_23", i64::from(pros >= 300), 1)?;
            record_achievement(ctx, "achieve_3_24", i64::from(aesth >= 200), 1)?;
        }
        for (id, delta, target) in [
            ("achieve_3_8", elite, 3),
            ("achieve_3_9", bosses, 1),
            ("achieve_3_13", power, 1000),
            ("achieve_3_14", aesth, 1000),
            ("achieve_3_15", pros, 1000),
            ("achieve_3_26", tasks, 50),
        ] {
            accumulate(ctx, id, delta, target)?;
        }
    }
    if action == Action::EatFood
        && ctx.save["current"]["troop"]["food"] != before["current"]["troop"]["food"]
    {
        accumulate(ctx, "achieve_3_28", 1, 20)?;
    }
    if action == Action::EventChoice {
        let sent = count(&ctx.save["current"]["troop"]["removeChar"])
            > count(&before["current"]["troop"]["removeChar"]);
        accumulate(ctx, "achieve_3_29", i64::from(sent), 10)?;
    }
    let total = ctx.data["achievementData"]
        .as_object()
        .map_or(59, |v| v.len() as i64);
    for (id, target) in [
        ("achieve_2_15", 10),
        ("achieve_2_16", (total + 1) / 2),
        ("achieve_2_17", total - 1),
    ] {
        let completed = count(&ctx.save["collect"]["complete"]["achievement"]);
        record_achievement(ctx, id, completed, target)?;
    }
    if ctx.save["collect"]["complete"]["achievement"]
        != before["collect"]["complete"]["achievement"]
    {
        economy::refresh_shop_goods(ctx);
    }
    Ok(completed_quests)
}

fn refresh_music(ctx: &mut Context<'_>, action: Action) -> Result<()> {
    let track = match action {
        Action::ChooseBand => "music_sandbox_v3_3",
        Action::HomeEnter
            if number(&ctx.save["base"]["level"])
                >= number(&ctx.data["gameConst"]["basementMapUnlockLevel"]) =>
        {
            "music_sandbox_v3_4"
        }
        Action::BattleStart => {
            let (_, stage) = super::super::stage(ctx)?;
            match stage["levelBgm"].as_str() {
                Some("sandbox_2_greenvalley") => "music_sandbox_v3_6",
                Some("sandbox_2_vibrantswamp") => "music_sandbox_v3_7",
                Some("sandbox_2_unexploitedmine") => "music_sandbox_v3_8",
                Some("sandbox_2_abandonedplate") => "music_sandbox_v3_9",
                _ => return Ok(()),
            }
        }
        _ => return Ok(()),
    };
    unlock_music(ctx, track)
}

fn unlock_music(ctx: &mut Context<'_>, id: &str) -> Result<()> {
    if ctx.data["archiveMusicUnlockData"][id].is_object() {
        add_unique(&mut ctx.save["collect"]["complete"]["music"], json!(id))?;
    }
    Ok(())
}
