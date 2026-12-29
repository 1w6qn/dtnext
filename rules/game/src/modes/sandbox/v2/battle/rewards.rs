use super::{Context, field, list};
use crate::battle::drop_patterns::mode_bundle;
use anyhow::{Context as _, Result};
use dtnext_rules_core::prelude::*;
use rand::{Rng, SeedableRng, rngs::StdRng, seq::SliceRandom};

type Items = Vec<(String, i64)>;

// PRTS「沙洲遗闻/陌域」的档位、互斥与范围。基础报酬已按下限入列，
// 仅在允许估算时补抽未公开权重的差额和物资组。
pub(super) fn rift(topic: &str, items: &mut Items, hunt: bool, level: i64, seed: u64) {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut increase = |suffix: &str| {
        let key = format!("{topic}_{suffix}");
        if let Some((_, count)) = items.iter_mut().find(|(id, _)| *id == key) {
            *count += i64::from(rng.gen_bool(0.5));
            return *count;
        }
        0
    };
    if !hunt {
        let mut materials: &[(&str, i64)] = match level {
            1 => &[("stone", 5), ("wood", 10), ("water", 10)],
            2 => &[("wood", 12), ("water", 12)],
            3 => &[("stone", 7), ("water", 14)],
            4 => &[("iron", 4), ("stone", 8)],
            5 => &[("iron", 5), ("stone", 9)],
            6 | 7 => &[("iron", 5), ("stone", 10)],
            _ => &[],
        };
        if level == 0 {
            increase("condiment");
        }
        if matches!(level, 0 | 2..=5 | 7) && increase("diamond") == 5 {
            materials = &[];
        }
        if let Some((id, count)) = materials.choose(&mut rng) {
            items.push((format!("{topic}_{id}"), *count));
        }
        return;
    }
    if (1..=6).contains(&level) {
        increase("preserve");
    }
    let mut draw = |pool: &[&str], min: i64, max: i64| {
        let count = rng.gen_range(min..=max);
        if count > 0 {
            let id = pool[rng.gen_range(0..pool.len())];
            items.push((format!("{topic}_{id}"), count));
        }
    };
    if level == 0 {
        draw(&["drop"], 0, 1);
        draw(&["flower"], 0, 1);
        return;
    }
    let min = if level == 7 { 2 } else { i64::from(level >= 2) };
    draw(&["beak", "shell", "drop"], min, 1 + i64::from(level >= 3));
    draw(&["dragon", "snake", "flower"], min, 1 + i64::from(level >= 4));
    if level >= 3 {
        draw(&["puree", "alcohol", "mud", "wings"], i64::from(level >= 6), 1);
        let food = [
            "food_47", "food_48", "food_49", "food_50", "food_51", "food_52",
            "food_45", "food_46",
        ];
        if level == 7 {
            draw(&food[..6], 1, 1);
            draw(&["food_45"], 0, 1);
            draw(&["food_46"], 0, 1);
        } else {
            draw(&food, 0, 1);
        }
    }
}

pub(super) fn first_stage(
    ctx: &Context<'_>,
    pending: &Value,
    configured: &[Value],
    seed: u64,
) -> Result<Items> {
    let stage = field(pending, "stageId")?;
    let key = format!("{}.{stage}", ctx.topic);
    let mode = "sandbox.firstStage";
    if let Some(items) = mode_bundle(ctx.package, mode, &key, seed) {
        return Ok(items.to_vec());
    }
    if configured.is_empty() || !dtnext_rules_drops::allow_estimates(ctx.package) {
        return Ok(Vec::new());
    }

    // 两组国服首通回包各 12 次。资源区、捕猎区优先沿用对应组合，
    // 其余区块从同候选的两类样本取整组，保留赤金与副产物的相关性。
    let dungeon = field(pending, "dungeon")?;
    let node = field(pending, "node")?;
    let kind = ctx.node_type(&ctx.save[dungeon]["map"]["node"][node]);
    let mut rng = StdRng::seed_from_u64(seed);
    let mut sources = ["01", "09"];
    if kind == Some("HUNT") || (kind != Some("COLLECT") && rng.gen_bool(0.5)) {
        sources.swap(0, 1);
    }
    for source in sources {
        let id = format!("{}_{source}", ctx.topic);
        let key = format!("{}.{id}", ctx.topic);
        let Some(items) = mode_bundle(ctx.package, mode, &key, rng.r#gen()) else {
            continue;
        };
        let base = list(&ctx.data["rewardConfigData"]["stageRewardDict"][&id]["rewardList"]);
        if !base.is_empty() && base.iter().all(|entry| configured.contains(entry)) {
            let mut selected = items.to_vec();
            // 扩展区块有额外候选，但没有这些物品的实测分布。沿用样本的掉落
            // 件数，有副产物时在当前区块的非赤金候选中等权分配。
            if configured.len() > base.len() {
                let gold = field(&ctx.data["basicConst"], "goldItemId")?;
                let extras: Vec<_> = configured.iter()
                    .filter_map(|row| row["rewardItem"].as_str().filter(|id| *id != gold))
                    .collect();
                for (item, _) in selected.iter_mut().filter(|(id, _)| id != gold) {
                    *item = extras.choose(&mut rng).context("首通掉落缺少副产物")?.to_string();
                }
            }
            return Ok(selected);
        }
    }
    Ok(Vec::new())
}

pub(super) fn raid(ctx: &Context<'_>, group: &str, seed: u64, stolen: i64) -> Result<Items> {
    let key = format!("{}.{group}", ctx.topic);
    let mut out = if let Some(items) = mode_bundle(ctx.package, "sandbox.raid", &key, seed) {
        items.to_vec()
    } else if dtnext_rules_drops::allow_estimates(ctx.package)
        && dtnext_rules_drops::lacks_weights(ctx.package, "sandbox.raid", &key)
    {
        estimate_raid(ctx, group, seed)?
    } else {
        Vec::new()
    };
    if stolen > 0 && matches!(group, "thief_group1" | "thief_group2" | "thief_group3") {
        out.push((field(&ctx.data["basicConst"], "goldItemId")?.to_owned(), stolen));
    }
    Ok(out)
}

// PRTS「沙洲遗闻/敌袭记录」给出三档赤金、食材折算和工事组合。按编组
// 及人数对应原包（走卒没有 normal_group4），档内未公开概率时等权。
fn estimate_raid(ctx: &Context<'_>, group: &str, seed: u64) -> Result<Items> {
    let mut rng = StdRng::seed_from_u64(seed);
    if group == "thief_group3" {
        // 仅有前两组的澄亮石组合，追回的赤金另取实际失窃量。
        let sample = if rng.gen_bool(0.5) { "thief_group1" } else { "thief_group2" };
        let key = format!("{}.{sample}", ctx.topic);
        return Ok(mode_bundle(ctx.package, "sandbox.raid", &key, seed)
            .unwrap_or_default().iter().filter(|(id, _)| id.ends_with("_diamond")).cloned().collect());
    }
    let (gold, spread, food) = match group {
        "normal_guide1" | "normal_guide2" | "normal_guide3" | "normal_guide4"
        | "normal_tutorial" => (40, 4, 2),
        "normal_group1" | "normal_group3" | "normal_group5" | "normal_group6"
        | "normal_group8" | "normal_group9" | "bandit_group1" | "bandit_group2"
        | "event_3" => (50, 4, 2),
        "normal_group2" | "normal_group7" | "normal_group10" | "normal_group11"
        | "bandit_group3" | "bandit_group4" | "event_1" | "elite_group1" | "elite_group2"
        | "elite_group3" | "elite_group4" | "elite_group5" | "elite_group6" | "elite_group7"
        | "elite_group10" => (75, 6, 2),
        "event_2" | "event_4" => (50, 4, 3),
        "elite_group8" | "elite_group9" => (99, 11, 3),
        "rally_group1" | "rally_group5" => (77, 7, 2),
        "rally_group2" | "rally_group3" | "rally_group4"
        | "wilder_group" | "slwazd_group" | "dva_group" => (100, 8, 3),
        "pilot_group" | "kodo_group" | "ghking_group" => (125, 10, 4),
        _ => return Ok(Vec::new()),
    };
    let gold = gold + spread * rng.gen_range(-1_i64..=1);
    let foods: &[(&str, i64)] = match food {
        2 => &[("crab", 8), ("venison", 3), ("beef", 2)],
        3 => &[("crab", 12), ("venison", 4), ("beef", 3)],
        _ => &[("venison", 6), ("beef", 4)],
    };
    let &(ingredient, count) = foods.choose(&mut rng).context("缺少敌袭食材")?;
    let mut out = vec![
        (field(&ctx.data["basicConst"], "goldItemId")?.to_owned(), gold),
        (format!("{}_{ingredient}", ctx.topic), count),
    ];
    let mut buildings = [5, 8, 10, 13];
    buildings.shuffle(&mut rng);
    let (take, upgrade) = match group {
        "wilder_group" | "slwazd_group" | "dva_group" => {
            out.push((format!("{}_wood", ctx.topic), 14));
            out.push((format!("{}_supermeat", ctx.topic), 1));
            (3, false)
        }
        "pilot_group" | "kodo_group" | "ghking_group" => {
            out.push((format!("{}_wood", ctx.topic), 20));
            out.push((format!("{}_supermeat", ctx.topic), 2));
            let extra = if rng.gen_bool(0.5) { 24 } else { 26 };
            out.push((format!("{}_building_{extra}", ctx.topic), 1));
            (2, true)
        }
        "event_3" => (0, false),
        _ => (usize::from(rng.gen_range(0..=buildings.len()) != 0), false),
    };
    for index in &buildings[..take] {
        let mut id = format!("{}_building_{index}", ctx.topic);
        if upgrade || (take == 3 && rng.gen_bool(0.5)) {
            id = field(&ctx.data["itemTrapData"][&id], "updatedItemId")?.to_owned();
        }
        out.push((id, 1));
    }
    Ok(out)
}
