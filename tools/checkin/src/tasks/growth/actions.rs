use super::{
    goals::{level_edge, Change, Goal, Goals, Milestone},
    *,
};
use anyhow::{bail, ensure};

pub(super) enum Request {
    Post(&'static str, Value),
    Start {
        inst: i64,
        index: usize,
        level: usize,
    },
    Complete {
        inst: i64,
        index: usize,
    },
    Manufacture {
        formula: &'static str,
        item: &'static str,
        times: i64,
        output: i64,
    },
}

pub(super) struct Action {
    pub request: Request,
    pub label: String,
    spent: Items,
    pub gained: Items,
}

pub(super) fn limit(config: &Value) -> usize {
    config["execute"]["maxActions"]
        .as_i64()
        .unwrap_or(20)
        .clamp(1, 100) as usize
}

pub(super) struct Preview {
    pub actions: Vec<Action>,
    pub notes: Vec<String>,
    stock: Items,
    max: usize,
}

impl Preview {
    fn new(ctx: &Context, max: usize) -> Self {
        Self {
            actions: Vec::new(),
            notes: Vec::new(),
            stock: inventory(&ctx.data),
            max,
        }
    }

    fn full(&self) -> bool {
        self.actions.len() >= self.max
    }

    fn push(&mut self, action: Action) {
        for (id, &count) in &action.spent {
            *self.stock.entry(id.clone()).or_default() -= count;
        }
        merge(&mut self.stock, &action.gained);
        self.actions.push(action);
    }

    pub fn describe(&self, catalog: &Catalog) -> Vec<String> {
        let mut lines = Vec::new();
        let mut spent = Items::new();
        let mut gained = Items::new();
        for action in &self.actions {
            lines.push(format!("计划执行 {}", action.label));
            merge(&mut spent, &action.spent);
            merge(&mut gained, &action.gained);
        }
        if !spent.is_empty() {
            lines.push(format!("预计消耗 {}", catalog.describe(&spent)))
        }
        if !gained.is_empty() {
            lines.push(format!("预计产出 {}", catalog.describe(&gained)))
        }
        if self.actions.is_empty() && self.notes.is_empty() {
            lines.push("没有可执行动作".into());
        }
        lines.extend(self.notes.iter().cloned());
        lines
    }
}

fn missing(costs: &Items, stock: &Items) -> Items {
    costs
        .iter()
        .filter_map(|(id, &count)| {
            let diff = count - quantity(stock, id);
            (diff > 0).then(|| (id.clone(), diff))
        })
        .collect()
}

fn synthesis(catalog: &Catalog, formula: &Formula, batches: i64) -> Action {
    let id = formula.id;
    let item = formula.item;
    let name = catalog.name(item);
    let output = batches * formula.output;
    let spent = formula
        .costs
        .iter()
        .map(|(id, count)| (id.clone(), count * batches))
        .collect();
    let gained = Items::from([(item.into(), output)]);
    let (request, label) = if formula.workshop {
        (
            Request::Post(
                "/building/workshopSynthesis",
                json!({"formulaId": id, "times": batches}),
            ),
            format!("加工站合成 {name}×{output}（配方 {id}，{batches} 次）"),
        )
    } else {
        (
            Request::Manufacture {
                formula: id,
                item,
                times: batches,
                output,
            },
            format!("制造站合成 {name}×{output}（临时切换配方 {id}，完成后恢复）"),
        )
    };
    Action {
        request,
        label,
        spent,
        gained,
    }
}

fn workshop(catalog: &Catalog, stock: &Items, shortages: &Items, path: &[&str]) -> Option<Action> {
    if path.len() > 4 {
        return None;
    }
    for (item, &count) in shortages {
        let Some(formula) = catalog.formulas.get(item.as_str()) else {
            continue;
        };
        if !formula.workshop || path.contains(&item.as_str()) {
            continue;
        }
        // 职业芯片可双向兑换，不能把目标本身反向换出去再换回来。
        if formula.costs.keys().any(|id| path.contains(&id.as_str())) {
            continue;
        }
        let affordable = formula.affordable(stock, formula.batches(count).min(99));
        if affordable > 0 {
            return Some(synthesis(catalog, formula, affordable));
        }
        let shortage = missing(&formula.costs, stock);
        let mut next = path.to_vec();
        next.push(item);
        if let Some(child) = workshop(catalog, stock, &shortage, &next) {
            return Some(child);
        }
    }
    None
}

fn material_action(
    catalog: &Catalog,
    stock: &Items,
    shortages: &Items,
    options: &Value,
) -> Option<Action> {
    if options["craft"] != false {
        if let Some(action) = workshop(catalog, stock, shortages, &[]) {
            return Some(action);
        }
    }
    if options["buyChipCatalyst"] != false {
        let mut demand = 0;
        for (item, &count) in shortages {
            if let Some(formula) = catalog.formulas.get(item.as_str()) {
                demand += formula.batches(count) * quantity(&formula.costs, CATALYST);
            }
        }
        let needed = quantity(shortages, CATALYST) + (demand - quantity(stock, CATALYST)).max(0);
        let count = needed.min(quantity(stock, CERTIFICATE) / CATALYST_PRICE);
        if count > 0 {
            let total = count * CATALYST_PRICE;
            return Some(Action {
                request: Request::Post(
                    "/shop/buyExtraGood",
                    json!({"goodId": CATALYST_GOOD, "count": count}),
                ),
                label: format!("采购芯片助剂×{count}（消耗 {total} 采购凭证）"),
                spent: Items::from([(CERTIFICATE.into(), total)]),
                gained: Items::from([(CATALYST.into(), count)]),
            });
        }
    }
    if options["manufactureChips"] != false {
        for (item, &count) in shortages {
            let Some(formula) = catalog.formulas.get(item.as_str()) else {
                continue;
            };
            if formula.workshop {
                continue;
            }
            let times = formula.batches(count);
            if formula.affordable(stock, times) == times {
                return Some(synthesis(catalog, formula, times));
            }
        }
    }
    None
}

pub(super) fn stock_preview(ctx: &Context, catalog: &Catalog, max: usize) -> Preview {
    let mut plan = Preview::new(ctx, max);
    for target in list(&ctx.config["battlePlan"]["stockTarget"]) {
        let item = target["itemId"].as_str().unwrap_or_default().trim();
        let count = num(&target["count"]);
        if item.is_empty() || count <= 0 {
            continue;
        }
        while quantity(&plan.stock, item) < count {
            if plan.full() {
                plan.notes
                    .push(format!("库存合成达到动作上限 {max}，剩余目标下次继续"));
                return plan;
            }
            let remaining = count - quantity(&plan.stock, item);
            let shortages = Items::from([(item.into(), remaining)]);
            let Some(action) = workshop(catalog, &plan.stock, &shortages, &[]) else {
                plan.notes.push(format!(
                    "{}还缺 {remaining}，没有可用加工站配方或材料不足",
                    catalog.name(item)
                ));
                break;
            };
            plan.push(action);
        }
    }
    plan
}

fn cards(catalog: &Catalog, stock: &Items, exp: i64) -> Result<(Items, i64)> {
    let mut remain = exp;
    let mut spent = Items::new();
    let mut best = None;
    for &(id, gain) in &catalog.cards {
        let have = quantity(stock, id);
        let take = (remain / gain).min(have);
        add(&mut spent, id, take);
        remain -= take * gain;
        if remain == 0 {
            return Ok((spent, 0));
        }
        if take < have
            && best
                .as_ref()
                .map_or(true, |(_, extra)| gain - remain < *extra)
        {
            let mut choice = spent.clone();
            add(&mut choice, id, 1);
            best = Some((choice, gain - remain));
        }
    }
    best.with_context(|| format!("作战记录不足，还差 {remain} 经验"))
}

fn level_action(
    catalog: &Catalog,
    stock: &Items,
    goal: &Goal,
    step: &Milestone,
    elite: usize,
    to: usize,
    exp: i64,
) -> Result<Action> {
    let op = &goal.operator;
    let (mut spent, mut extra) = cards(catalog, stock, exp)?;
    let mut mats: Vec<_> = catalog
        .cards
        .iter()
        .filter_map(|(id, _)| {
            let count = quantity(&spent, id);
            (count > 0).then(|| json!({"id": id, "count": count, "type": "CARD_EXP"}))
        })
        .collect();
    let mut gold = quantity(&step.costs, GOLD);
    let cap = op.cap(catalog.leveling, elite)?;
    for level in to..cap {
        if extra <= 0 {
            break;
        }
        let (need, price) = level_edge(catalog.leveling, elite, level)?;
        gold += if extra >= need {
            price
        } else {
            ((price as f32 / need as f32) * extra as f32).round() as i64
        };
        extra -= need;
    }
    let have = quantity(stock, GOLD);
    ensure!(have >= gold, "升级龙门币不足，需 {gold}，已有 {have}");
    if gold > 0 {
        mats.push(json!({"id": GOLD, "count": gold, "type": "GOLD"}));
        add(&mut spent, GOLD, gold);
    }
    Ok(Action {
        request: Request::Post(
            "/charBuild/upgradeChar",
            json!({"charInstId": op.inst, "expMats": mats}),
        ),
        label: format!(
            "升级{}至精英{elite} Lv{to}，消耗{}",
            op.name,
            catalog.describe(&spent)
        ),
        spent,
        gained: Items::new(),
    })
}

fn next(
    catalog: &Catalog,
    plan: &Preview,
    goals: &Goals,
    goal: &Goal,
    step: &Milestone,
    options: &Value,
) -> Result<(Action, bool)> {
    let op = &goal.operator;
    let inst = op.inst;
    let name = &op.name;
    let (request, label) = match step.change {
        Change::Level { elite, to, exp } => {
            ensure!(options["levelUp"] != false, "已关闭升级执行");
            return Ok((
                level_action(catalog, &plan.stock, goal, step, elite, to, exp)?,
                true,
            ));
        }
        Change::Evolve(phase) => {
            ensure!(options["evolve"] != false, "已关闭精英化执行");
            (
                Request::Post(
                    "/charBuild/evolveChar",
                    json!({"charInstId": inst, "destEvolvePhase": phase}),
                ),
                format!("{name}晋升至精英{phase}"),
            )
        }
        Change::Skill { to, required } => {
            ensure!(options["skill"] != false, "已关闭技能升级");
            ensure!(
                goal.target.elite >= required,
                "技能 {to} 级需要精英{required}"
            );
            (
                Request::Post(
                    "/charBuild/upgradeSkill",
                    json!({"charInstId": inst, "targetLevel": to}),
                ),
                format!("{name}技能升至 {to} 级"),
            )
        }
        Change::Mastery {
            index,
            to,
            required,
        } => {
            ensure!(options["mastery"] != false, "已关闭专精执行");
            ensure!(goal.target.skill_level >= 7, "专精需要技能达到 7 级");
            ensure!(goal.target.elite >= required, "专精需要精英{required}");
            ensure!(
                op.unlocked[index] || goal.target.elite > op.current.elite,
                "技能{}尚未解锁",
                index + 1
            );
            ensure!(!goals.room.slot.is_empty(), "没有训练室，无法开始专精");
            ensure!(goals.room.level >= to as i64, "训练室等级不足以专精 M{to}");
            (
                Request::Start {
                    inst,
                    index,
                    level: to,
                },
                format!("开始{name}技能{}专精 M{to}", index + 1),
            )
        }
    };
    let shortages = missing(&step.costs, &plan.stock);
    if shortages.is_empty() {
        return Ok((
            Action {
                request,
                label,
                spent: step.costs.clone(),
                gained: Items::new(),
            },
            true,
        ));
    }
    if let Some(action) = material_action(catalog, &plan.stock, &shortages, options) {
        return Ok((action, false));
    }
    bail!("{label}缺少{}", catalog.describe(&shortages))
}

pub(super) fn preview(ctx: &Context, catalog: &Catalog, goals: &Goals, max: usize) -> Preview {
    let options = &ctx.config["battlePlan"]["growth"]["execute"];
    let mut plan = Preview::new(ctx, max);
    if let Some((inst, name, index, level)) = &goals.finished {
        plan.push(Action {
            request: Request::Complete {
                inst: *inst,
                index: *index,
            },
            label: format!("领取{name}技能{}专精 M{level}", index + 1),
            spent: Items::new(),
            gained: Items::new(),
        });
    }
    if let Some(reason) = &goals.busy {
        plan.notes.push(reason.clone());
        return plan;
    }
    'goal: for goal in &goals.goals {
        let op = &goal.operator;
        if op.inst <= 0 {
            continue;
        }
        if goal.done {
            plan.notes.push(format!("{}已达到培养目标", op.name));
        }
        for step in &goal.steps {
            loop {
                if plan.full() {
                    plan.notes
                        .push(format!("达到动作上限 {max}，剩余目标下次继续"));
                    return plan;
                }
                match next(catalog, &plan, goals, goal, step, options) {
                    Ok((action, completes_step)) => {
                        let started = matches!(action.request, Request::Start { .. });
                        plan.push(action);
                        if started {
                            plan.notes.push("开始专精后等待训练结束，下次继续".into());
                            return plan;
                        }
                        if completes_step {
                            break;
                        }
                    }
                    Err(reason) => {
                        plan.notes.push(format!("{}暂未执行，{reason}", op.name));
                        continue 'goal;
                    }
                }
            }
        }
    }
    plan
}
