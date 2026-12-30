use super::{
    actions::{self, Action, Preview, Request},
    goals::{Goals, Training},
    *,
};
use anyhow::ensure;
use std::collections::BTreeSet;

fn preview(ctx: &Context, catalog: &Catalog, stock_only: bool, max: usize) -> Preview {
    if stock_only {
        return actions::stock_preview(ctx, catalog, max);
    }
    let goals = Goals::resolve(ctx, catalog);
    let mut plan = actions::preview(ctx, catalog, &goals, max);
    plan.notes.extend(goals.notes);
    plan
}

pub(super) fn run(
    ctx: &mut Context,
    catalog: &Catalog,
    stock_only: bool,
    max: usize,
) -> Result<String> {
    let title = if stock_only {
        "库存合成"
    } else {
        "养成执行"
    };
    if ctx.dry {
        let plan = preview(ctx, catalog, stock_only, max);
        for line in plan.describe(catalog) {
            ctx.detail(line)
        }
        return Ok(format!(
            "{title}（演练）计划 {} 个动作，未发送请求",
            plan.actions.len()
        ));
    }
    let mut completed = 0;
    let mut stock_batches = BTreeSet::new();
    while completed < max {
        let plan = preview(ctx, catalog, stock_only, 1);
        let Some(action) = plan.actions.first() else {
            break;
        };
        if stock_only {
            if let Request::Post("/building/workshopSynthesis", payload) = &action.request {
                let batch = (payload["formulaId"].to_string(), num(&payload["times"]));
                if !stock_batches.insert(batch) {
                    ctx.detail("本轮已按相同配方和次数合成，停止重复请求");
                    break;
                }
            }
        }
        let before = progress(&ctx.data, action);
        execute(ctx, catalog, action)
            .with_context(|| format!("{title}已执行 {completed} 个动作，{}失败", action.label))?;
        if before == progress(&ctx.data, action) {
            ctx.detail(format!(
                "{}未见进度变化，本轮停止，避免重复消耗",
                action.label
            ));
            break;
        }
        ctx.detail(format!("已执行 {}", action.label));
        completed += 1;
        if matches!(action.request, Request::Start { .. }) {
            break;
        }
    }
    let remaining = preview(ctx, catalog, stock_only, max);
    if completed == max && !remaining.actions.is_empty() {
        ctx.detail(format!("本轮达到动作上限 {max}，剩余计划下次继续"));
    }
    if !remaining.actions.is_empty() {
        ctx.detail("剩余计划")
    }
    for line in remaining.describe(catalog) {
        ctx.detail(line)
    }
    Ok(format!("{title}已执行 {completed} 个动作"))
}

// 只比较这一步的目标。库存里无关的被动收入不能成为重发同一笔消耗的依据。
fn progress(data: &Value, action: &Action) -> Value {
    let character = |inst: i64| &data["troop"]["chars"][inst.to_string()];
    match &action.request {
        Request::Start { .. } => {
            let room = Training::read(data);
            json!([room.state, room.index])
        }
        Request::Complete { inst, index } => {
            let room = Training::read(data);
            json!([
                room.state,
                character(*inst)["skills"][*index]["specializeLevel"]
            ])
        }
        Request::Post(path, payload) if path.starts_with("/charBuild/") => {
            let op = character(num(&payload["charInstId"]));
            json!([
                op["level"],
                op["exp"],
                op["evolvePhase"],
                op["mainSkillLvl"]
            ])
        }
        _ => Value::Array(
            action
                .gained
                .keys()
                .map(|id| data["inventory"][id].clone())
                .collect(),
        ),
    }
}

fn execute(ctx: &mut Context, catalog: &Catalog, action: &Action) -> Result<()> {
    match &action.request {
        Request::Post(path, payload) => {
            ctx.post(path, payload.clone())?;
        }
        Request::Complete { inst, index } => {
            let room = Training::read(&ctx.data);
            ensure!(
                room.inst == *inst && room.index.map_or(true, |i| i == *index),
                "训练位学员或技能已变更"
            );
            ctx.post("/building/completeUpgradeSpecialization", json!({}))?;
        }
        Request::Start { inst, index, level } => {
            let room = Training::read(&ctx.data);
            ensure!(
                !room.slot.is_empty() && room.level >= *level as i64,
                "训练室等级不足以专精 M{level}"
            );
            ensure!(
                !matches!(room.state, 1 | 2),
                "训练室仍有训练进行中或等待领取"
            );
            if room.inst != *inst {
                let trainer = if room.trainer > 0 && room.trainer != *inst {
                    room.trainer
                } else {
                    -1
                };
                ctx.post(
                    "/building/assignChar",
                    json!({
                        "roomSlotId": room.slot, "charInstIdList": [trainer, inst],
                    }),
                )?;
                let assigned = Training::read(&ctx.data);
                ensure!(
                    assigned.inst == *inst && !matches!(assigned.state, 1 | 2),
                    "训练位未切换至目标学员"
                );
            }
            ctx.post(
                "/building/upgradeSpecialization",
                json!({"skillIndex": index}),
            )?;
        }
        Request::Manufacture {
            formula,
            item,
            times,
            output,
        } => {
            manufacture(ctx, catalog, formula, item, *times, *output)?;
        }
    }
    Ok(())
}

fn change_solution(ctx: &mut Context, slot: &str, formula: &str, count: i64) -> Result<()> {
    ctx.post(
        "/building/changeManufactureSolution",
        json!({
            "roomSlotId": slot, "targetFormulaId": formula, "solutionCount": count,
        }),
    )?;
    ensure!(
        ctx.data["building"]["rooms"]["MANUFACTURE"][slot]["formulaId"] == formula,
        "制造站 {slot} 未切换至配方 {formula}"
    );
    Ok(())
}

fn restore(
    ctx: &mut Context,
    catalog: &Catalog,
    slot: &str,
    formula: &str,
    count: i64,
) -> Result<()> {
    let original = &catalog.building["manufactFormulas"][formula];
    ensure!(original.is_object(), "找不到原配方 {formula}");
    let costs = materials(&original["costs"], "itemId");
    let stock = inventory(&ctx.data);
    let available = costs.iter().fold(count, |max, (id, price)| {
        max.min(quantity(&stock, id) / price)
    });
    ensure!(available > 0, "恢复原配方 {formula} 材料不足");
    ctx.restore_manufacture(slot, formula, available)
}

fn manufacture(
    ctx: &mut Context,
    catalog: &Catalog,
    formula: &str,
    item: &str,
    times: i64,
    output: i64,
) -> Result<()> {
    let rooms = &ctx.data["building"]["rooms"]["MANUFACTURE"];
    let (slot, room) = entries(rooms)
        .min_by_key(|(id, _)| *id)
        .context("没有可用的制造站")?;
    let slot = slot.to_owned();
    let original = room["formulaId"].as_str().unwrap_or_default().to_owned();
    let cap = catalog.building["constants"]["manufactInputCapacity"]
        .as_i64()
        .unwrap_or(99);
    let original_count = room["remainSolutionCnt"]
        .as_i64()
        .unwrap_or(cap)
        .clamp(1, cap);
    let recipe = catalog.formulas.get(item).context("缺少双芯片配方")?;
    let stock = inventory(&ctx.data);
    ensure!(
        recipe.affordable(&stock, cap) >= times,
        "制造站材料或容量不足"
    );
    let before = quantity(&stock, item);
    change_solution(ctx, &slot, formula, times)?;
    let settle = (|| -> Result<()> {
        ctx.wait((times + 1) as u64)?;
        ctx.post(
            "/building/settleManufacture",
            json!({"roomSlotIdList": [slot], "supplement": 1}),
        )?;
        Ok(())
    })();
    if !original.is_empty() && original != formula {
        if let Err(reason) = restore(ctx, catalog, &slot, &original, original_count) {
            ctx.detail(format!(
                "制造站 {slot} 恢复配方 {original} 失败，{reason:#}"
            ));
            if settle.is_ok() {
                return Err(reason);
            }
        }
    }
    settle?;
    let gain = num(&ctx.data["inventory"][item]) - before;
    ensure!(
        gain >= output,
        "制造站产出不足，{}预计 {output} 件，实际增加 {gain} 件",
        catalog.name(item)
    );
    Ok(())
}
