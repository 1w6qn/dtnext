use crate::{data::table, tasks::Context};
use anyhow::{Context as ErrorContext, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;

mod actions;
mod execute;
mod goals;
mod planning;
mod sources;

pub(crate) use sources::available;

const GOLD: &str = "4001";
const CERTIFICATE: &str = "4006";
const CATALYST: &str = "32001";
const CATALYST_GOOD: &str = "ES_xShdShopPerm1_3";
const CATALYST_PRICE: i64 = 90;
type Items = BTreeMap<String, i64>;

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn entries(value: &Value) -> impl Iterator<Item = (&str, &Value)> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| (key.as_str(), value))
}

fn num(value: &Value) -> i64 {
    value.as_i64().unwrap_or(0)
}

fn quantity(items: &Items, id: &str) -> i64 {
    items.get(id).copied().unwrap_or(0)
}

fn add(items: &mut Items, id: &str, count: i64) {
    if count > 0 {
        *items.entry(id.into()).or_default() += count;
    }
}

fn merge(items: &mut Items, costs: &Items) {
    for (id, &count) in costs {
        add(items, id, count);
    }
}

fn inventory(data: &Value) -> Items {
    let mut items: Items = entries(&data["inventory"])
        .map(|(id, value)| (id.into(), num(value).max(0)))
        .collect();
    if let Some(gold) = data["status"]["gold"].as_i64() {
        items.insert(GOLD.into(), gold.max(0));
    }
    items
}

fn materials(data: &Value, key: &str) -> Items {
    let mut items = Items::new();
    for cost in list(data) {
        if let Some(id) = cost[key].as_str() {
            add(&mut items, id, num(&cost["count"]));
        }
    }
    items
}

struct Formula {
    id: &'static str,
    item: &'static str,
    output: i64,
    workshop: bool,
    costs: Items,
}

impl Formula {
    fn batches(&self, missing: i64) -> i64 {
        1 + (missing - 1) / self.output
    }

    fn affordable(&self, inventory: &Items, max: i64) -> i64 {
        self.costs.iter().fold(max, |limit, (id, cost)| {
            limit.min(quantity(inventory, id) / cost)
        })
    }
}

struct Catalog {
    chars: &'static Value,
    leveling: &'static Value,
    items: &'static Value,
    formulas: BTreeMap<&'static str, Formula>,
    cards: Vec<(&'static str, i64)>,
    building: &'static Value,
}

impl Catalog {
    fn load() -> Result<Self> {
        let building = table("building")?;
        let mut formulas = BTreeMap::new();
        for (section, workshop) in [("workshopFormulas", true), ("manufactFormulas", false)] {
            let mut rows: Vec<_> = entries(&building[section]).collect();
            rows.sort_by_key(|(id, _)| id.parse::<u32>().unwrap_or(u32::MAX));
            for (id, row) in rows {
                // 只有双芯片可以在短暂换线后立即收取，其余制造站配方留给基建排产。
                if !workshop && (row["formulaType"] != "F_ASC" || row["costPoint"] != 1) {
                    continue;
                }
                let item = row["itemId"].as_str().context("配方缺少产物编号")?;
                let output = row["count"]
                    .as_i64()
                    .filter(|n| *n > 0)
                    .context("配方产量无效")?;
                let mut costs = materials(&row["costs"], "itemId");
                add(&mut costs, GOLD, num(&row["goldCost"]));
                formulas.entry(item).or_insert(Formula {
                    id,
                    item,
                    output,
                    workshop,
                    costs,
                });
            }
        }
        let items = table("item_table")?;
        let mut cards: Vec<_> = entries(&items["expItems"])
            .filter_map(|(id, card)| card["gainExp"].as_i64().filter(|v| *v > 0).map(|v| (id, v)))
            .collect();
        cards.sort_by_key(|(_, gain)| std::cmp::Reverse(*gain));
        Ok(Self {
            chars: table("character_table")?,
            leveling: table("leveling")?,
            items: &items["items"],
            formulas,
            cards,
            building,
        })
    }

    fn name<'a>(&self, id: &'a str) -> &'a str {
        self.items[id]["name"].as_str().unwrap_or(id)
    }

    fn describe(&self, items: &Items) -> String {
        items
            .iter()
            .map(|(id, count)| format!("{}×{count}", self.name(id)))
            .collect::<Vec<_>>()
            .join("、")
    }
}

fn has_goals(growth: &Value) -> bool {
    !list(&growth["goals"]).is_empty() || growth["autoTraining"]["enabled"] == true
}

pub(crate) fn completed(ctx: &Context) -> Vec<usize> {
    let saved = &ctx.account.config["battlePlan"]["growth"];
    let active = &ctx.config["battlePlan"]["growth"];
    if saved["autoRemoveCompleted"] == false
        || active["autoRemoveCompleted"] == false
        || list(&saved["goals"]).is_empty()
        || saved["goals"] != active["goals"]
        || !ctx.data["troop"]["chars"].is_object()
    {
        return Vec::new();
    }
    let Ok(catalog) = Catalog::load() else {
        return Vec::new();
    };
    goals::Goals::resolve(ctx, &catalog)
        .goals
        .into_iter()
        .filter(|goal| goal.done)
        .filter_map(|goal| goal.index)
        .filter(|&i| saved["goals"][i]["manual"] != true)
        .collect()
}

fn merge_plan(ctx: &mut Context, plan: Value) {
    let explicit = &ctx.config["battlePlan"];
    let mut stages = Vec::new();
    for id in list(&plan["stages"])
        .iter()
        .chain(list(&explicit["stages"]))
        .filter_map(Value::as_str)
    {
        if !stages.contains(&id) {
            stages.push(id)
        }
    }
    let mut targets = Vec::<Value>::new();
    for entry in list(&explicit["stockTarget"])
        .iter()
        .chain(list(&plan["stockTarget"]))
    {
        let Some(id) = entry["itemId"].as_str().filter(|id| !id.is_empty()) else {
            continue;
        };
        let count = num(&entry["count"]).max(0);
        if let Some(old) = targets.iter_mut().find(|value| value["itemId"] == id) {
            old["count"] = json!(count.max(num(&old["count"])));
        } else {
            targets.push(json!({"itemId": id, "count": count}));
        }
    }
    ctx.plan["stages"] = json!(stages);
    ctx.plan["stockTarget"] = Value::Array(targets);
    ctx.metrics["growthPlan"] = plan.clone();
    ctx.plan["growthPlan"] = plan;
}

pub(crate) fn growth(ctx: &mut Context) -> Result<String> {
    let config = &ctx.config["battlePlan"]["growth"];
    if !has_goals(config) {
        return Ok("没有可用的养成目标".into());
    }
    let catalog = Catalog::load()?;
    let goals = goals::Goals::resolve(ctx, &catalog);
    let (plan, mut details, summary) = planning::build(ctx, &catalog, &goals)?;
    let preview = actions::preview(ctx, &catalog, &goals, actions::limit(config));
    let count = preview.actions.len();
    details.extend(preview.describe(&catalog));
    if config["execute"]["enabled"] != true {
        details.push("养成执行未开启，以上动作仅供预览".into());
    } else {
        details.push("执行前将按作战后的库存重新规划".into());
    }
    merge_plan(ctx, plan);
    for line in details {
        ctx.detail(line);
    }
    Ok(format!("{summary}，当前可执行 {count} 个动作"))
}

pub(crate) fn stock_craft(ctx: &mut Context) -> Result<String> {
    let plan = &ctx.config["battlePlan"];
    if plan["stockCraft"] != true {
        return Ok("库存自动合成未开启".into());
    }
    if list(&plan["stockTarget"]).is_empty() {
        return Ok("没有库存目标，无需合成".into());
    }
    execute::run(ctx, &Catalog::load()?, true, 20)
}

pub(crate) fn growth_apply(ctx: &mut Context) -> Result<String> {
    let growth = &ctx.config["battlePlan"]["growth"];
    if growth["execute"]["enabled"] != true {
        return Ok("养成执行未开启".into());
    }
    if !has_goals(growth) {
        return Ok("没有可用的养成目标".into());
    }
    let max = actions::limit(growth);
    execute::run(ctx, &Catalog::load()?, false, max)
}
