use super::trade::passed;
use super::*;

pub(super) fn level_row<'a>(ctx: &Context<'a>, level: i64) -> Option<&'a Value> {
    rows(&ctx.data["basementUpdateDatas"]).find(|row| row["baseLevel"].as_i64() == Some(level))
}

pub(super) fn base_progress(data: &Value, save: &Value, level: &Value) -> Result<Vec<[i64; 2]>> {
    level["conditions"].as_array().context("缺少基地升级条件列表")?.iter()
        .map(|cond| {
            let param = &cond["param"];
            match name(cond, "limitCond")? {
                "BaseHasTrap" => {
                    let building = param[1].as_str().context("基地升级条件缺少建筑")?;
                    let owned = base_layout::deployed(data, &save["base"], building);
                    Ok([owned, condition_param(param)?])
                }
                "BaseRating" => Ok([number(&save["base"]["score"]), condition_param(param)?]),
                "FinishNode" => {
                    let node = param[0].as_str().context("基地升级条件缺少节点")?;
                    Ok([i64::from(passed(save, node)), 1])
                }
                condition => bail!("未知的基地升级条件：{condition}"),
            }
        })
        .collect()
}

pub(in super::super) fn home_upgrade(ctx: &mut Context<'_>) -> Result<Value> {
    let next = number(&ctx.save["base"]["level"]) + 1;
    let row = level_row(ctx, next).context("基地已达到最高等级")?;
    let progress = sync_base(ctx)?;
    ensure!(
        progress.iter().all(|[current, goal]| current >= goal),
        "基地升级条件未达成"
    );
    let mut grants = Vec::new();
    for reward in row["rewards"].as_array().context("缺少基地升级奖励列表")? {
        let item = name(reward, "id")?;
        let ty = ctx
            .package
            .enum_text(dtnext_rules_core::reward::ITEM_TYPE_ENUM, &reward["type"])
            .context("基地升级奖励类型无效")?;
        let amount = count(reward)?;
        grants.push((item, ty, amount));
    }
    let costs = row["items"].as_object().context("缺少基地升级消耗表")?;
    for (id, cost) in costs {
        let cost = cost.as_i64().filter(|n| *n >= 0)
            .with_context(|| format!("基地升级消耗 {id} 无效"))?;
        change(&mut ctx.save["inventory"]["coin"], id, -cost)?;
    }
    ctx.save["base"]["level"] = json!(next);
    if let Some(wonder) = row["wonderId"].as_str().filter(|id| !id.is_empty()) {
        add_unique(&mut ctx.save["base"]["wonder"], json!(wonder))?;
    }
    let mut items = Vec::new();
    for (id, ty, count) in grants {
        dtnext_rules_core::item::grant(ctx.player, Some(ctx.package), ctx.now, id, ty, count)?;
        items.push(json!({"id":id,"type":ty,"count":count}));
    }
    Ok(json!({"items":items}))
}

fn find_building(building: &Value, pos: &Value) -> Option<(String, usize)> {
    entries(building).find_map(|(id, list)| {
        rows(list)
            .position(|placed| &placed["pos"] == pos)
            .map(|index| (id.to_owned(), index))
    })
}

fn remove_building(ctx: &mut Context<'_>, item: &str, index: usize) -> Result<Value> {
    let building = ctx.save["base"]["building"]
        .as_object_mut()
        .context("基地建筑不存在")?;
    let list = building[item].as_array_mut().context("基地建筑不存在")?;
    let placement = list.remove(index);
    if list.is_empty() {
        building.remove(item);
    }
    Ok(placement)
}

fn put_building(ctx: &mut Context<'_>, item: &str, placement: Value) -> Result<()> {
    let list = &mut ctx.save["base"]["building"][item];
    if list.is_null() {
        *list = json!([]);
    }
    list.as_array_mut()
        .context("基地建筑布局无效")?
        .push(placement);
    Ok(())
}

fn build_op(ctx: &mut Context<'_>, operation: &Value) -> Result<()> {
    let pos = &operation["pos"];
    let level = number(&ctx.save["base"]["level"]);
    match operation["type"].as_i64() {
        Some(1) => {
            let item = name(operation, "itemId")?;
            let dir = operation["dir"].as_i64().context("缺少建筑朝向")?;
            let trap_id = base_layout::validate_placement(
                ctx.data,
                &ctx.save["base"],
                item,
                parse_cell(pos).context("基地坐标无效")?,
                dir,
            )?;
            let limits = &ctx.data["baseTrapDeployMap"][trap_id];
            if !limits.is_null() {
                let mut allowed = 0;
                let mut current = None;
                for limit in limits.as_array().context("基地部署上限列表无效")? {
                    let required = limit.config_count("baseLevel")?;
                    if required <= level && current.is_none_or(|prev| prev <= required) {
                        current = Some(required);
                        allowed = limit.config_count("maxDeployCnt")?;
                    }
                }
                let used = base_layout::deployed(ctx.data, &ctx.save["base"], item);
                ensure!(used < allowed, "该建筑已达到部署上限");
            }
            change(&mut ctx.save["inventory"]["trap"], item, -1)?;
            put_building(ctx, item, json!({"pos":pos,"dir":dir}))?;
        }
        Some(2) => {
            let (item, index) = find_building(&ctx.save["base"]["building"], pos)
                .context("没有可升级的建筑")?;
            let row = ctx.data["baseTrapUpgradeData"]
                .get(&item)
                .context("该建筑无法升级")?;
            let upgrade = name(row, "upgradeItemId")?;
            ensure!(
                operation["itemId"]
                    .as_str()
                    .is_none_or(|id| id == item || id == upgrade),
                "基地建筑不匹配"
            );
            ensure!(
                row["upgradeCondition"] == "BaseLevel"
                    && level >= condition_param(&row["upgradeParamList"])?,
                "建筑升级条件未达成"
            );
            let costs = row["costCoinList"].as_array()
                .filter(|costs| !costs.is_empty())
                .context("缺少建筑升级消耗")?;
            for cost in costs {
                let coin = coin_id(ctx.data, &cost["coinType"])?;
                change(
                    &mut ctx.save["inventory"]["coin"],
                    coin,
                    -cost.config_count("coinCount")?,
                )?;
            }
            let placement = remove_building(ctx, &item, index)?;
            put_building(ctx, upgrade, placement)?;
        }
        Some(3) => {
            let (item, index) = find_building(&ctx.save["base"]["building"], pos)
                .context("没有可收起的建筑")?;
            ensure!(
                operation["itemId"].as_str().is_none_or(|id| id == item),
                "基地建筑不匹配"
            );
            remove_building(ctx, &item, index)?;
            change(&mut ctx.save["inventory"]["trap"], &item, 1)?;
        }
        Some(4) => {
            let cleaner = name(&ctx.data["gameConst"], "baseCleanerItemId")?;
            let cell = parse_cell(pos).context("基地坐标无效")?;
            base_layout::validate_clean(ctx.data, &ctx.save["base"], cell)?;
            ctx.save["base"]["debris"]
                .as_array_mut()
                .context("基地清理记录无效")?
                .push(pos.clone());
            change(&mut ctx.save["inventory"]["trap"], cleaner, -1)?;
        }
        _ => bail!("未知的基地建造操作"),
    }
    Ok(())
}

fn update_animals(ctx: &mut Context<'_>, request: &Value) -> Result<()> {
    let Some(animals) = request
        .get("catchedAnimals")
        .filter(|value| !value.is_null())
    else {
        return Ok(());
    };
    let animals = animals.as_array().context("无效的兽栏数据")?;
    let mut positions = BTreeSet::new();
    let known: BTreeMap<_, _> = entries(&ctx.data["buildAnimalData"])
        .filter_map(|(id, row)| Some((row["enemyId"].as_str()?, (id, on(&row["isLegend"])))))
        .collect();
    let mut totals = BTreeMap::<&str, i64>::new();
    for animal in animals {
        let pos = parse_cell(&animal["pos"]).context("基地坐标无效")?;
        ensure!(positions.insert(pos), "同一地块的兽栏重复");
        let (building, _) = find_building(&ctx.save["base"]["building"], &animal["pos"])
            .context("该地块没有兽栏")?;
        let enemy = animal["enemy"].as_object().context("无效的兽栏动物")?;
        let trap_id = base_layout::trap_id(ctx.data, &building);
        let large = trap_id == Some("trap_603_xb2ofnc2");
        ensure!(
            enemy.is_empty() || large || trap_id == Some("trap_602_xb2ofnc"),
            "该地块没有兽栏"
        );
        for (id, count) in enemy {
            let (item, legend) = *known.get(id.as_str()).context("未知的基地动物")?;
            let count = count
                .as_i64()
                .filter(|count| (0..=64).contains(count))
                .context("无效的基地动物数量")?;
            ensure!(count == 0 || !legend || large, "大型野生动物需要大型兽栏");
            *totals.entry(item).or_default() += count;
        }
    }
    for (item, data) in entries(&ctx.data["buildAnimalData"]) {
        let enemy = name(data, "enemyId")?;
        let old = rows(&ctx.save["base"]["animal"])
            .map(|pen| number(&pen["enemy"][enemy]))
            .sum::<i64>();
        let new = totals.get(item).copied().unwrap_or_default();
        if old != new {
            change(&mut ctx.save["inventory"]["trap"], item, old - new)?;
        }
    }
    ctx.save["base"]["animal"] = json!(animals);
    Ok(())
}

pub(in super::super) fn home_save(ctx: &mut Context<'_>, request: &Value) -> Result<Value> {
    let operations = request["operation"]
        .as_array()
        .context("缺少基地建造操作")?;
    let min_level = ctx.data["gameConst"].config_count("basementMapUnlockLevel")?;
    ensure!(
        operations.is_empty() || number(&ctx.save["base"]["level"]) >= min_level,
        "基地建设尚未解锁"
    );
    for operation in operations {
        build_op(ctx, operation)?;
    }
    update_animals(ctx, request)?;
    for output in rows(&request["npcOutput"]) {
        let id = name(output, "npcId")?;
        let npc = ctx.data["npcData"].get(id).context("未知的基地访客")?;
        let home = name(&ctx.data["gameConst"], "basementNodeId")?;
        let projected = rows(&ctx.save["npc"]["base"]["trap"])
            .chain(rows(&ctx.save["npc"]["normal"][home]))
            .any(|entry| entry["id"] == id && on(&entry["enable"]));
        ensure!(projected, "无效的基地访客");
        ensure!(
            output["dialogue"]
                .as_i64()
                .is_some_and(|dialogue| { npc["dialogIds"][dialogue.to_string()].is_string() })
                && matches!(output["isFinished"].as_i64(), Some(0 | 1)),
            "无效的访客对话结果"
        );
        ctx.private["homeNpc"][id] = output.clone();
    }
    Ok(json!({}))
}
