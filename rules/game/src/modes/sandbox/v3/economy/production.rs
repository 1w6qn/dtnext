use super::building::{base_progress, level_row};
use super::trade::{good_available, passed};
use super::*;

fn base_score(ctx: &Context<'_>, building_score: i64) -> i64 {
    let score = &ctx.data["buildScoreData"];
    let base = &ctx.save["base"];
    let mut total = building_score;
    total += rows(&base["wonder"])
        .filter_map(Value::as_str)
        .map(|id| number(&score[id]["buildScore"]))
        .sum::<i64>();
    total += rows(&ctx.save["npc"]["base"]["trap"])
        .filter(|npc| on(&npc["enable"]))
        .filter_map(|npc| npc["id"].as_str())
        .chain(rows(&ctx.save["npc"]["base"]["enemy"]).filter_map(Value::as_str))
        .map(|id| number(&score[id]["buildScore"]))
        .sum::<i64>();
    total +=
        rows(&base["debris"]).count() as i64 * number(&score["trap_594_xb2ostn"]["buildScore"]);
    total += entries(&ctx.data["buildAnimalData"])
        .filter_map(|(id, row)| {
            let enemy = row["enemyId"].as_str()?;
            let usage = ctx.items[id]["itemUsage"].as_str()?;
            let (_, amount) = usage.split_once("为基地提供")?;
            let (amount, _) = amount.split_once("建造评分")?;
            let bonus: i64 = amount.parse().ok()?;
            let kept: i64 = rows(&base["animal"])
                .map(|pen| number(&pen["enemy"][enemy]).max(0))
                .sum();
            Some(bonus * kept)
        })
        .sum::<i64>();
    total
}

fn in_range(from: &Building<'_>, to: &Building<'_>) -> bool {
    let range = &from.transfer["attackRangeData"];
    let rotation = (from.dir - number(&range["direction"])).rem_euclid(4);
    rows(&range["grids"]).any(|grid| {
        let row = number(&grid["row"]);
        let col = number(&grid["col"]);
        let [row, col] = match rotation {
            1 => [col, -row],
            2 => [-row, -col],
            3 => [-col, row],
            _ => [row, col],
        };
        to.footprint()
            .any(|cell| cell == [from.pos[0] + row, from.pos[1] + col])
    })
}

fn skill_param(transfer: &Value) -> Result<f64> {
    name(transfer, "skillParam")?
        .parse::<f64>().ok()
        .filter(|value| value.is_finite() && *value >= 0.0)
        .context("基地电力技能参数无效")
}

pub(super) fn production(ctx: &Context<'_>, buildings: &[Building<'_>]) -> Result<(i64, Value)> {
    let constants = &ctx.data["gameConst"];
    let mut cores = Vec::new();
    let mut supplies = Vec::new();
    let mut producers = Vec::new();
    let mut amplifiers = Vec::new();
    for item in buildings {
        if item.transfer.is_null() {
            continue;
        }
        match item.transfer.config_i64("calType")? {
            1 => cores.push(item),
            2 => supplies.push(item),
            3 => producers.push(item),
            4 => amplifiers.push((item, skill_param(item.transfer)?)),
            _ => bail!("未知的基地电力计算类型"),
        }
    }
    if cores.is_empty() {
        let id = name(constants, "collectionBaseGoldId")?;
        let interval = constants.config_positive("collectionMinTime")?;
        let gold = constants.config_count("collectionBaseGoldCount")? * 3600 / interval;
        return Ok((0, json!({(id): gold})));
    }
    let additions = producers.into_iter().filter(|item| {
        let needed = list(&item.transfer["supplyType"]);
        !needed.is_empty() && needed.iter().all(|kind| {
            supplies.iter().any(|supply| {
                list(&supply.transfer["supplyType"]).contains(kind) && in_range(item, supply)
            })
        })
    });
    let mut power = 0;
    for source in cores.iter().copied().chain(additions) {
        let factor = amplifiers.iter()
            .filter(|(amplifier, _)| in_range(amplifier, source))
            .map(|(_, factor)| *factor)
            .fold(1.0, f64::max);
        power += (skill_param(source.transfer)? * factor).floor() as i64;
    }
    let power = power.min(constants.config_count("electricPowerMax")?);
    let mut conversion = BTreeMap::<&str, i64>::new();
    for core in cores {
        let output = &core.transfer["powerOutput"];
        for id in output.as_object().context("缺少基地电力产出表")?.keys() {
            *conversion.entry(id).or_default() += (rate(output, id)? * 10_000.0).round() as i64;
        }
    }
    let rates: BTreeMap<_, _> = conversion
        .into_iter()
        .map(|(id, rate)| (id, power * rate / 10_000))
        .filter(|(_, rate)| *rate > 0)
        .collect();
    Ok((power, json!(rates)))
}

pub(in super::super) fn sync_base(ctx: &mut Context<'_>) -> Result<Vec<[i64; 2]>> {
    let level = number(&ctx.save["base"]["level"]);
    let board = Board::read(ctx.data, &ctx.save["base"])?;
    let (power, rates) = production(ctx, &board.buildings)?;
    let score = base_score(ctx, board.score(ctx.data, &ctx.save["base"])?);
    ctx.save["base"]["score"] = json!(score);
    ctx.private["electricPower"] = json!(power);
    if level >= ctx.data["gameConst"].config_count("basementMapUnlockLevel")? {
        let state = &mut ctx.save["base"]["production"];
        if !on(&state["unlock"]) {
            state["unlock"] = json!(true);
            state["harvestTs"] = json!(ctx.now);
            state["refreshTs"] = json!(ctx.now);
        }
        state["rate"] = rates;
    }
    let next = level_row(ctx, level + 1)
        .map(|row| base_progress(ctx.data, &ctx.save, row))
        .transpose()?
        .unwrap_or_default();
    ctx.save["base"]["cond"] = json!(next);
    refresh_shop_goods(ctx);
    if !on(&ctx.private["energyCoreGranted"]) {
        let gold = name(&ctx.data["gameConst"], "basementGoldItemId")?;
        let mut initial_core = None;
        for (id, row) in entries(&ctx.data["electricTransferData"]) {
            if row.config_i64("calType")? == 1 && rate(&row["powerOutput"], gold)? <= 0.100_001 {
                initial_core = Some(id);
                break;
            }
        }
        if let Some(id) = initial_core {
            let has_core =
                |item: &str| ctx.data["electricTransferData"][item]["calType"] == 1;
            let owns_core = entries(&ctx.save["inventory"]["trap"])
                .any(|(item, count)| has_core(item) && number(count) > 0)
                || entries(&ctx.save["base"]["building"])
                    .any(|(item, list)| has_core(item) && rows(list).next().is_some());
            if owns_core || passed(&ctx.save, "sandbox_2_node_03") {
                if !owns_core {
                    change(&mut ctx.save["inventory"]["trap"], id, 1)?;
                }
                ctx.private["energyCoreGranted"] = json!(true);
            }
        }
    }
    Ok(next)
}

pub(in super::super) fn refresh_shop_goods(ctx: &mut Context<'_>) {
    for (id, _) in entries(&ctx.data["baseShopGoodData"]) {
        if good_available(ctx, id) && ctx.save["base"]["shop"]["good"][id].is_null() {
            ctx.save["base"]["shop"]["good"][id] = json!({"count":0});
        }
    }
}

pub(super) fn cap_base_coin(ctx: &mut Context<'_>, id: &str) -> Result<()> {
    let cap = ctx.data["gameConst"].config_count("baseCoinMax")?;
    if cap > 0 && number(&ctx.save["inventory"]["coin"][id]) > cap {
        ctx.save["inventory"]["coin"][id] = json!(cap);
    }
    Ok(())
}

pub(in super::super) fn harvest(ctx: &mut Context<'_>) -> Result<Value> {
    sync_base(ctx)?;
    let production = &ctx.save["base"]["production"];
    ensure!(on(&production["unlock"]), "基地生产尚未解锁");
    let constants = &ctx.data["gameConst"];
    let start = number(&production["harvestTs"]);
    if start <= 0 {
        ctx.save["base"]["production"]["harvestTs"] = json!(ctx.now);
        return Ok(json!({}));
    }
    let elapsed = ctx
        .now
        .saturating_sub(start)
        .min(constants.config_count("collectionMaxTime")?);
    if elapsed < constants.config_positive("collectionMinTime")? {
        return Ok(json!({}));
    }
    let gains: Vec<_> = entries(&production["rate"])
        .map(|(id, rate)| (id.to_owned(), number(rate).saturating_mul(elapsed) / 3600))
        .filter(|(_, amount)| *amount > 0)
        .collect();
    if gains.is_empty() {
        return Ok(json!({}));
    }
    for (id, amount) in gains {
        change(&mut ctx.save["inventory"]["coin"], &id, amount)?;
        cap_base_coin(ctx, &id)?;
    }
    ctx.save["base"]["production"]["harvestTs"] = json!(ctx.now);
    Ok(json!({}))
}

pub(super) fn current_stage_id<'a>(ctx: &Context<'a>) -> Result<&'a str> {
    let node = name(&ctx.save["current"], "nodeId")?;
    name(&ctx.data["mainMapData"]["nodes"][node], "stageId")
}
