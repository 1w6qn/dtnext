use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};

use super::{
    Context, append_once, array_mut, challenge, economy, field, flag, list, num, raid, rift,
    strings, world,
};
use crate::sandbox_v2::racing;

type Items = BTreeMap<String, i64>;

fn accrue(items: &mut Items, id: &str, count: i64) {
    if count > 0 {
        let total = items.entry(id.to_string()).or_default();
        *total = total.saturating_add(count);
    }
}

fn bundles(items: &Items) -> Vec<Value> {
    items
        .iter()
        .map(|(id, count)| json!({"id": id, "count": count}))
        .collect()
}

fn pos(value: &Value) -> Option<Value> {
    let row = value["row"].as_i64()?;
    let col = value["col"].as_i64()?;
    ((0..=255).contains(&row) && (0..=255).contains(&col)).then(|| json!([row, col]))
}

fn entity_group(data: &Value, id: &str) -> &'static str {
    let config = &data["gameConst"];
    if config["baseTrapId"] == id {
        return "base";
    }
    if config["portableTrapId"] == id {
        return "port";
    }
    if config["doorTrapId"] == id {
        return "gate";
    }
    if config["mineTrapId"] == id {
        return "mine";
    }
    if config["nestTrapId"] == id {
        return "nest";
    }
    if strings(&config["neutralBossEnemyId"]).any(|v| v == id) {
        return "cave";
    }
    if data["rewardConfigData"]["trapRewardDict"][id].is_object() {
        return "collect";
    }
    if data["rewardConfigData"]["enemyRewardDict"][id]["rewardItemType"] == 14 {
        return "insect";
    }
    "trap"
}

fn apply_entities(
    ctx: &mut Context<'_>,
    dungeon: &str,
    node: &str,
    output: &Value,
    enemy_rush: bool,
) -> (bool, bool, Vec<String>) {
    let mut target_cleared = false;
    let mut base_lost = false;
    let mut bosses = Vec::new();
    let state = &mut ctx.save[dungeon]["stage"]["node"][node];
    if !enemy_rush {
        if let Some(map) = output["exploredMap"].as_str().filter(|s| s.len() <= 16_384) {
            state["view"] = json!(map);
        }
    }
    for entry in list(&output["entityStatus"]).iter().take(4096) {
        let Some(id) = entry["key"]["entityId"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() < 120)
        else {
            continue;
        };
        let Some(pos) = pos(&entry["key"]["position"]) else {
            continue;
        };
        let value = &entry["value"];
        let group = entity_group(ctx.data, id);
        if enemy_rush && !matches!(group, "base" | "port" | "gate") {
            continue;
        }
        let dead = flag(&value["isDead"]);
        let hp = value["hpRatio"].as_i64().unwrap_or(10_000).clamp(0, 10_000);
        let hp = if dead { 0 } else { hp };
        let mut entity = json!({"key": id, "pos": pos, "isDead": i32::from(dead), "hpRatio": hp});
        if value["count"].is_array() && matches!(group, "collect" | "insect") {
            entity["count"] = json!(
                list(&value["count"])
                    .iter()
                    .take(2)
                    .map(|v| num(v).clamp(0, 10_000))
                    .collect::<Vec<_>>()
            );
        }
        if matches!(group, "collect" | "cave") && value["extraParam"].is_i64() {
            entity["extraParam"] = value["extraParam"].clone();
        }
        if dead {
            target_cleared |= matches!(group, "gate" | "mine" | "nest" | "cave");
            base_lost |= matches!(group, "base" | "port");
            if group == "cave" {
                bosses.push(id.to_string());
            }
        }
        let entities = array_mut(&mut state[group]);
        if let Some(prior) = entities
            .iter_mut()
            .find(|row| row["pos"] == pos && row["key"] == id)
        {
            *prior = entity;
        } else {
            entities.push(entity);
        }
    }
    for info in list(&output["killedEnemies"])
        .iter()
        .take(if enemy_rush { 0 } else { 4096 })
    {
        if (3..=4).contains(&list(info).len()) && list(info).iter().all(|v| v.as_u64().is_some()) {
            append_once(&mut state["actionKill"], info.clone());
        }
    }
    if dungeon == "main" {
        for boss in &bosses {
            append_once(&mut ctx.save["base"]["bossKill"], json!(boss));
        }
    }
    (target_cleared, base_lost, bosses)
}

fn apply_construction(
    ctx: &mut Context<'_>,
    dungeon: &str,
    node: &str,
    pending: &Value,
    output: &Value,
) -> Result<Items> {
    let previous = list(&ctx.save[dungeon]["stage"]["node"][node]["building"]).to_vec();
    let mut buildings = previous.clone();
    let manifest = &pending["toolStock"];
    let mut costs = Items::new();
    if let Some(items) = output["constructItems"].as_object() {
        for (id, count) in items {
            let Some(initial) = manifest[id].as_i64() else {
                continue;
            };
            let left = count
                .as_i64()
                .filter(|left| (0..=initial).contains(left))
                .context("战报工具余量无效")?;
            accrue(&mut costs, id, initial - left);
        }
    }
    let mut placed = Items::new();
    for entry in list(&output["placedItems"]).iter().take(4096) {
        let Some(id) = entry["key"]["itemId"].as_str() else {
            continue;
        };
        if !ctx.data["itemTrapData"][id].is_object() {
            continue;
        }
        let Some(pos) = pos(&entry["key"]["position"]) else {
            continue;
        };
        let hp = num(&entry["value"]["hpRatio"]).clamp(0, 10_000);
        let existing = buildings
            .iter()
            .position(|row| row["pos"] == pos && row["key"] == id);
        if hp == 0 {
            if let Some(index) = existing {
                buildings.remove(index);
            }
            continue;
        }
        let dir = entry["value"]["direction"].clone();
        let building = json!({"key": id, "pos": pos, "hpRatio": hp, "dir": dir});
        if let Some(index) = existing {
            buildings[index] = building;
        } else if ctx.items[id]["itemType"] == "BUILDING"
            && manifest[id].as_i64().is_some()
            && !buildings.iter().any(|row| row["pos"] == pos)
        {
            accrue(&mut placed, id, 1);
            buildings.push(building);
        }
    }
    for (id, count) in placed {
        ensure!(count <= num(&manifest[&id]), "战报部署设施超出工具箱容量");
        let spent = costs.entry(id).or_default();
        *spent = (*spent).max(count);
    }
    for (id, count) in &costs {
        economy::change_item(ctx, id, -*count)?;
    }
    if ctx.ordinary_mode() {
        let uses = costs.iter()
            .filter(|(id, _)| matches!(id.as_str(),
                "sandbox_1_tactical_44" | "sandbox_1_tactical_45" | "sandbox_1_tactical_46"
                | "sandbox_1_tactical_47" | "sandbox_1_tactical_48" | "sandbox_1_tactical_49"
            ))
            .map(|(_, count)| *count)
            .sum::<i64>();
        if uses > 0 {
            economy::add_achievement(ctx, "achieve_3_33", uses, 1);
            economy::add_achievement(ctx, "achieve_3_34", uses, 10);
        }
    }
    if buildings != previous {
        ctx.save[dungeon]["stage"]["node"][node]["building"] = json!(buildings);
        economy::refresh_building_runes(ctx);
        update_node_runes(ctx, dungeon, node)?;
    }
    Ok(costs)
}

fn update_node_runes(ctx: &mut Context<'_>, dungeon: &str, node: &str) -> Result<()> {
    if matches!(
        ctx.node_type(&ctx.save[dungeon]["map"]["node"][node]),
        Some("HOME" | "HOME_OUTPOST" | "HOME_PORTABLE" | "HOME_PORTABLE_RIFT")
    ) {
        return Ok(());
    }
    let buildings = list(&ctx.save[dungeon]["stage"]["node"][node]["building"]).to_vec();
    let upgrades = ctx.data["nodeUpgradeData"].as_object().context("缺少区块升级配置")?;
    let mut added = 0;
    for (id, target) in upgrades {
        let item_type = ctx.package.enum_text(
            dtnext_rules_core::tables::SANDBOX_ITEM_TYPE,
            &target["itemType"],
        ).context("区块升级所需的道具类型无效")?;
        let count = buildings
            .iter()
            .filter(|placed| {
                let Some(key) = placed["key"].as_str() else {
                    return false;
                };
                ctx.data["itemTrapData"][key]["itemTag"] == target["itemTag"]
                    && ctx.items[key]["itemType"] == item_type
                    && num(&ctx.items[key]["itemRarity"]) >= num(&target["itemRarity"])
            })
            .count() as i64;
        if count >= num(&target["itemCnt"]) && num(&target["itemCnt"]) > 0 {
            added += i64::from(append_once(&mut ctx.save["buff"]["rune"]["node"][node], json!(id)));
        } else if let Some(runes) = ctx.save["buff"]["rune"]["node"][node].as_array_mut() {
            runes.retain(|rune| rune != id);
        }
    }
    if added > 0 && ctx.ordinary_mode() {
        economy::add_achievement(ctx, "achieve_2_8", added, 2);
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Hunt {
    pub(super) captured: i64,
    pub(super) caught_beasts: i64,
    pub(super) defeated_beasts: i64,
    pub(super) defeated_deer: i64,
    pub(super) defeated_turtles: i64,
    pub(super) caught_packbeasts: i64,
}

impl Hunt {
    fn capture(
        &mut self,
        data: &Value,
        enemy: &str,
        shiny: bool,
        count: i64,
        rewards: &mut Items,
    ) -> Result<()> {
        // 战斗记录野生敌人的 ID，畜养表按同物种入栏后的敌人 ID 索引。
        let livestock = match enemy {
            "enemy_7004_xbdeer" => "enemy_7036_xbdeerb",
            "enemy_7004_xbdeer_2" => "enemy_7036_xbdeerb_2",
            "enemy_7005_xbbull" => "enemy_7037_xbbullb",
            "enemy_7005_xbbull_2" => "enemy_7037_xbbullb_2",
            "enemy_7006_xbcrab" => "enemy_7038_xbcrabb",
            "enemy_7006_xbcrab_2" => "enemy_7038_xbcrabb_2",
            "enemy_7015_xbcrab2" => "enemy_7040_xbcrab2b",
            "enemy_7021_xbmoth" => "enemy_7042_xbmothb",
            "enemy_7007_xbbird" => "enemy_7039_xbbirdb",
            "enemy_7020_xbtor" => "enemy_7041_xbtorb",
            "enemy_7047_xbdit" => "enemy_7048_xbditb",
            "enemy_7049_xbnum" => "enemy_7050_xbnumb",
            "enemy_7051_xbcas" => "enemy_7052_xbcasb",
            "enemy_7054_xbsmi" => "enemy_7055_xbsmib",
            "enemy_7057_xbrok" => "enemy_7058_xbrokb",
            _ => anyhow::bail!("缺少野生动物 {enemy} 的畜养配置"),
        };
        let key = if shiny { "shinyLivestockItemId" } else { "livestockItemId" };
        let item = field(&data["livestockProduceData"][livestock], key)?;
        accrue(rewards, item, count);
        self.captured += count;
        match enemy {
            "enemy_7051_xbcas" | "enemy_7054_xbsmi" | "enemy_7057_xbrok" => self.caught_beasts += count,
            "enemy_7049_xbnum" => self.caught_packbeasts += count,
            _ => {}
        }
        Ok(())
    }
}

fn drops(ctx: &mut Context<'_>, dungeon: &str, node: &str, output: &Value) -> Result<(Items, Hunt)> {
    let mut rewards = Items::new();
    let config = &ctx.data["rewardConfigData"];
    if let Some(items) = output["entityDroppedThisLevel"].as_object() {
        for (entity, amount) in items {
            let count = num(amount);
            if count <= 0 {
                continue;
            }
            let trap = &config["trapRewardDict"][entity];
            let enemy = &config["enemyRewardDict"][entity];
            let row = if trap.is_object() { trap } else { enemy };
            if let Some(id) = row["rewardItemId"]
                .as_str()
                .filter(|id| ctx.items[*id].is_object())
            {
                let cap = if trap.is_object() {
                    let n = list(&output["entityStatus"])
                        .iter()
                        .filter(|entry| entry["key"]["entityId"] == entity.as_str())
                        .count();
                    let per_entity = num(&row["count"]).max(1);
                    (n.max(1) as i64)
                        .saturating_mul(per_entity)
                        .saturating_mul(2)
                } else {
                    300
                };
                accrue(&mut rewards, id, count.min(cap));
            }
        }
    }
    // SandboxOutput 的 1、2 分别为普通和闪光猎获。catchedAnimals 保存兽栏分配。
    let mut hunt = Hunt::default();
    for (detail, shiny) in [("1", false), ("2", true)] {
        if let Some(catches) = output["enemyDeathDetail"][detail].as_object() {
            for (enemy, count) in catches {
                if num(count) > 0 {
                    hunt.capture(ctx.data, enemy, shiny, num(count), &mut rewards)?;
                }
            }
        }
    }
    if let Some(catches) = output["caughtRacers"].as_object() {
        for (id, count) in catches {
            let item_id = ctx.data["racingData"]["enemyItemMap"][id]
                .as_str()
                .or_else(|| config["enemyRewardDict"][id]["rewardItemId"].as_str())
                .unwrap_or(id);
            if ctx.items[item_id]["itemType"] != "INSECT" {
                continue;
            }
            for _ in 0..num(count).clamp(0, 15) {
                if racing::capture(ctx, item_id)?.is_some() {
                    accrue(&mut rewards, item_id, 1);
                }
            }
        }
    }
    let rares = &mut ctx.save[dungeon]["enemy"]["rareAnimal"];
    if let Some(rares) = rares.as_object_mut() {
        let details = &output["uniEnemyDeathDetail"];
        let defeated = strings(&output["huntedUniEnemies"])
            .chain(details.as_object().into_iter().flat_map(|rows| rows.keys().map(String::as_str)))
            .collect::<BTreeSet<_>>();
        for id in defeated {
            let Some(rare) = rares.get(id).filter(|row| row["path"].get(0).and_then(Value::as_str) == Some(node)) else {
                continue;
            };
            let enemy = field(rare, "enemyId")?;
            if let Some(detail @ (1 | 2)) = details[id].as_i64() {
                hunt.capture(ctx.data, enemy, detail == 2, 1, &mut rewards)?;
            } else {
                match enemy {
                    "enemy_7051_xbcas" | "enemy_7054_xbsmi" | "enemy_7057_xbrok" => hunt.defeated_beasts += 1,
                    "enemy_7007_xbbird" => hunt.defeated_deer += 1,
                    "enemy_7020_xbtor" => hunt.defeated_turtles += 1,
                    _ => {}
                }
            }
            rares.remove(id);
        }
        if let Some(statuses) = output["uniEnemyStatus"].as_object() {
            for (id, status) in statuses {
                if let Some(prior) = rares
                    .get_mut(id)
                    .filter(|row| row["path"].get(0).and_then(Value::as_str) == Some(node))
                {
                    prior["extra"] =
                        json!({"hpRatio": num(&status["hpRatio"]).clamp(0, 10_000), "found": true});
                }
            }
        }
    }
    if ctx.ordinary_mode() {
        for (count, first, ten) in [
            (hunt.defeated_beasts, "achieve_3_28", "achieve_3_29"),
            (hunt.caught_beasts, "achieve_3_30", "achieve_3_31"),
        ] {
            if count > 0 {
                economy::add_achievement(ctx, first, count, 1);
                economy::add_achievement(ctx, ten, count, 10);
            }
        }
    }
    for (id, count) in &rewards {
        if ctx.items[id]["itemType"] != "INSECT" {
            economy::change_item(ctx, id, *count)?;
            if !flag(&ctx.save["status"]["isChallenge"]) {
                if ctx.items[id]["itemType"] == "ANIMAL" {
                    crate::medal_progress::record_sandbox_v2_catch(ctx.player, ctx.topic, id, *count)?;
                }
                ctx.mission("SandboxGainItems", *count, Some(id))?;
            }
        }
    }
    Ok((rewards, hunt))
}

fn random_rewards(ctx: &mut Context<'_>, pending: &Value, won: bool, first: bool) -> Result<Items> {
    let mut rewards = Items::new();
    if !won || !first {
        return Ok(rewards);
    }
    let stage = field(pending, "stageId")?;
    let node = field(pending, "node")?;
    let configured = list(&ctx.data["rewardConfigData"]["stageRewardDict"][stage]["rewardList"]);
    let seq=num(&ctx.private["battleSeq"]).max(0) as u64;
    let seed=crate::tower::tower_seed(ctx.uid,seq,ctx.now,node);
    let key=format!("{}.{stage}",ctx.topic);
    // The native list names possible items but not the draw count or their weights.
    if let Some(items)=crate::battle::drop_patterns::mode_bundle(ctx.package,"sandbox.firstStage",&key,seed){
        ensure!(items.iter().all(|(id,_)|ctx.items[id].is_object() && configured.iter().any(|r|r["rewardItem"]==id.as_str())),
            "生息首通掉落与当前原包候选不符");
        for (id,n) in items {economy::change_item(ctx,id,*n)?;accrue(&mut rewards,id,*n);}
    } else if !configured.is_empty() {tracing::debug!(stage,"生息首通额外候选缺少件数或权重，仅结算已确认的采集与作战产物");}
    Ok(rewards)
}

pub(super) fn finish_world(
    ctx: &mut Context<'_>,
    pending: &Value,
    output: &Value,
    won: bool,
    kills: i64,
) -> Result<Value> {
    let dungeon = field(pending, "dungeon")?;
    let node = field(pending, "node")?;
    let is_rush = !list(&pending["rush"]).is_empty();
    let first = num(&ctx.save[dungeon]["stage"]["node"][node]["state"]) < 2;
    let (target_cleared, base_lost, bosses) = apply_entities(ctx, dungeon, node, output, is_rush);
    let costs = apply_construction(ctx, dungeon, node, pending, output)?;
    let (mut rewards, hunt) = if is_rush {
        (Items::new(), Hunt::default())
    } else {
        drops(ctx, dungeon, node, output)?
    };
    let raids = raid::settle(ctx, dungeon, node, &pending["rush"], output, won)?;
    for (item, count) in &raids.rewards {
        economy::change_item(ctx, item, *count)?;
        accrue(&mut rewards, item, *count);
    }
    let succeeded = if is_rush {
        let repelled = !base_lost && (raids.cleared > 0 || won);
        if repelled && target_cleared {
            world::complete_node(ctx, dungeon, node, true)?;
        }
        repelled
    } else {
        world::complete_node(ctx, dungeon, node, !base_lost && (won || target_cleared))?
    };
    let mut random = random_rewards(ctx, pending, succeeded && !is_rush, first)?;
    let mut push = Vec::new();
    if dungeon == "rift" {
        rift::battle_progress(
            ctx, node, output, kills, &hunt, &rewards, &bosses, &raids, base_lost,
        );
    } else if flag(&ctx.save["status"]["isChallenge"]) {
        let enemy_kill = &mut ctx.save["challenge"]["cur"]["enemyKill"];
        *enemy_kill = json!(num(enemy_kill).saturating_add(raids.cleared));
        if base_lost {
            challenge::mark_settlement(ctx);
        }
    } else {
        let crafts: BTreeSet<String> = strings(&ctx.save["bag"]["craft"]).map(str::to_owned).collect();
        push.extend(world::battle_clear_story(
            ctx,
            node,
            succeeded && !is_rush,
            &bosses,
            &raids.cleared_sources,
        )?);
        push.extend(world::battle_story(ctx, node, &output["npcOutput"])?);
        for item in strings(&ctx.save["bag"]["craft"]) {
            if !crafts.contains(item) {
                accrue(&mut random, item, 1);
            }
        }
        if !is_rush {
            raid::record_crabs(ctx, output)?;
        }
        if base_lost {
            ctx.save["status"]["state"] = json!(3);
        }
    }
    if succeeded && ctx.ordinary_main(dungeon) {
        if ctx.save[dungeon]["map"]["node"][node]["weatherLv"] == 3 {
            economy::record_achievement(ctx, "achieve_3_12", 1, 1);
        }
        if ctx.node_type(&ctx.save[dungeon]["map"]["node"][node]) == Some("HOME_OUTPOST") {
            economy::add_achievement(ctx, "achieve_3_13", 1, 5);
        }
        for id in strings(&pending["operators"]) {
            ctx.record_battle_operator(id)?;
        }
    }
    let mut response = json!({"success": succeeded, "rewards": bundles(&rewards), "randomRewards": bundles(&random),
        "costItems": bundles(&costs), "isEnemyRush": is_rush, "enemyRushCount": if is_rush { json!([raids.current, raids.total]) } else { json!([]) }});
    if !push.is_empty() {
        response["pushMessage"] = json!(push);
    }
    Ok(response)
}
