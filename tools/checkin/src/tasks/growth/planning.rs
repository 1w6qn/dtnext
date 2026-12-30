use super::{
    goals::{Change, Goals},
    sources::Drops,
    *,
};

const MAX_DEPTH: usize = 6;

struct Expansion<'a> {
    catalog: &'a Catalog,
    drops: &'a Drops,
    expand: bool,
    direct_first: bool,
    on_hand: Items,
    demand: Items,
    missing: Items,
    crafts: Items,
    routes: Vec<Value>,
    extra_gold: i64,
    saved_ap: f64,
}

impl Expansion<'_> {
    fn direct(&self, item: &str) -> Option<f64> {
        self.drops
            .sources(item)
            .first()
            .map(|s| s.expected_ap_per_item)
    }

    fn unit_cost(&self, item: &str, path: &[&str]) -> Option<f64> {
        let direct = self.direct(item);
        let craft = self.craft_cost(item, path);
        match (direct, craft) {
            (Some(a), Some(b)) => Some(a.min(b)),
            _ => direct.or(craft),
        }
    }

    fn craft_cost(&self, item: &str, path: &[&str]) -> Option<f64> {
        if !self.expand || self.direct_first || path.len() >= MAX_DEPTH || path.contains(&item) {
            return None;
        }
        let formula = self.catalog.formulas.get(item)?;
        let mut next = path.to_vec();
        next.push(item);
        let mut sum = 0.0;
        for (id, &count) in &formula.costs {
            if id == GOLD {
                continue;
            }
            sum += self.unit_cost(id, &next)? * count as f64;
        }
        Some(sum / formula.output as f64)
    }

    fn visit(&mut self, item: &str, count: i64, path: &[&str], details: &mut Vec<String>) {
        add(&mut self.demand, item, count);
        let remaining = self.on_hand.entry(item.into()).or_default();
        let take = count.min(*remaining);
        *remaining -= take;
        let need = count - take;
        if need == 0 {
            return;
        }
        let direct = self.direct(item);
        let craft = self.craft_cost(item, path);
        let formula = self.catalog.formulas.get(item);
        let mut use_formula = false;
        if let Some(f) = formula.filter(|_| self.expand) {
            let missing_source = !self.drops.index.contains_key(item);
            let ready = f.costs.iter().all(|(id, &cost)| {
                id == GOLD || quantity(&self.on_hand, id) >= cost * f.batches(need)
            });
            let cheaper = craft.is_some_and(|ap| direct.map_or(true, |other| ap + 1e-9 < other));
            use_formula = missing_source || (!self.direct_first && (ready || cheaper));
            if use_formula && (path.len() >= MAX_DEPTH || path.contains(&item)) {
                let mut names: Vec<_> = path.iter().map(|id| self.catalog.name(id)).collect();
                names.push(self.catalog.name(item));
                details.push(format!(
                    "合成链成环或超过 {MAX_DEPTH} 层，停止展开 {}",
                    names.join("→")
                ));
                use_formula = false;
            }
        }
        let chosen = if use_formula {
            "craft"
        } else if direct.is_some() {
            "farm"
        } else {
            "none"
        };
        self.routes.push(json!({
            "itemId": item, "name": self.catalog.name(item), "required": need,
            "directApPerItem": direct, "craftApPerItem": craft, "chosen": chosen,
        }));
        let Some(formula) = formula.filter(|_| use_formula) else {
            add(&mut self.missing, item, need);
            return;
        };
        let batches = formula.batches(need);
        add(&mut self.crafts, item, batches);
        add(&mut self.on_hand, item, batches * formula.output - need);
        if let Some((a, b)) = direct.zip(craft) {
            self.saved_ap += (a - b).max(0.0) * need as f64;
        }
        let mut next = path.to_vec();
        next.push(item);
        for (id, &cost) in &formula.costs {
            if id == GOLD {
                self.extra_gold += cost * batches;
            } else {
                self.visit(id, cost * batches, &next, details);
            }
        }
    }

    fn craft_steps(&self, details: &mut Vec<String>) -> Vec<Value> {
        self.crafts.iter().map(|(item, &times)| {
            let formula = &self.catalog.formulas[item.as_str()];
            let name = self.catalog.name(item);
            let station = if formula.workshop { "加工站" } else { "制造站" };
            let costs: Vec<_> = formula.costs.iter().filter(|(id, _)| id.as_str() != GOLD)
                .map(|(id, &count)| json!({"itemId": id, "itemName": self.catalog.name(id), "count": count})).collect();
            details.push(format!("{station}合成 {name} ×{}，共 {times} 次，每次消耗{}",
                times * formula.output, self.catalog.describe(&formula.costs)));
            json!({
                "itemId": item, "itemName": name, "formulaId": formula.id,
                "station": if formula.workshop { "WORKSHOP" } else { "MANUFACTURE" },
                "outputCount": formula.output, "crafts": times, "goldCost": quantity(&formula.costs, GOLD), "costs": costs,
            })
        }).collect()
    }
}

pub(super) fn build(
    ctx: &Context,
    catalog: &Catalog,
    goals: &Goals,
) -> Result<(Value, Vec<String>, String)> {
    let config = &ctx.config["battlePlan"]["growth"];
    let strategy = if config["strategy"] == "direct-first" {
        "direct-first"
    } else {
        "min-ap"
    };
    let limit = config["maxStages"].as_i64().unwrap_or(8).clamp(1, 30) as usize;
    let mut details = goals.notes.clone();
    let mut needs = Items::new();
    let mut exp = 0;
    let mut met = 0;
    let mut targets = Vec::new();
    for goal in &goals.goals {
        let op = &goal.operator;
        let done = goal.done;
        if done {
            met += 1
        }
        let mut goal_costs = Items::new();
        let mut goal_exp = 0;
        for step in &goal.steps {
            merge(&mut goal_costs, &step.costs);
            if let Change::Level { exp: amount, .. } = step.change {
                goal_exp += amount
            }
        }
        exp += goal_exp;
        merge(&mut needs, &goal_costs);
        let name = &op.name;
        let state = if done { "（已达标）" } else { "" };
        details.push(format!(
            "{name} {} → {}{state}",
            op.current.label(),
            goal.target.label()
        ));
        let materials: Vec<_> = goal_costs
            .iter()
            .map(|(id, count)| json!({"itemId": id, "name": catalog.name(id), "count": count}))
            .collect();
        let id = goal.raw["charId"].as_str().unwrap_or_default().trim();
        let mut spec = json!({"charId":id});
        for field in ["elite", "level", "skillLevel", "mastery"] {
            if let Some(value) = goal.raw[field].as_i64() {
                spec[field] = json!(value)
            }
        }
        if let Some(slots) = goal.raw["mastery"].as_array() {
            spec["mastery"] = json!(slots.iter().map(Value::as_i64).collect::<Vec<_>>());
        }
        let mut current = serde_json::to_value(&op.current)?;
        current["charId"] = json!(id);
        current["owned"] = json!(op.inst > 0);
        targets.push(json!({
            "index":goal.index, "goal":spec, "name":name, "owned":op.inst > 0,
            "description":format!("{} {}", name, goal.target.label()),
            "current": current, "target":goal.target, "alreadyMet":done, "needs":materials,
            "gold":quantity(&goal_costs, GOLD), "exp":goal_exp,
        }));
    }
    let gold = needs.remove(GOLD).unwrap_or(0);
    let stock = inventory(&ctx.data);
    let drops = Drops::load(ctx, catalog)?;
    let mut expansion = Expansion {
        catalog,
        drops: &drops,
        expand: config["expandCrafting"] != false,
        direct_first: strategy == "direct-first",
        on_hand: stock.clone(),
        demand: Items::new(),
        missing: Items::new(),
        crafts: Items::new(),
        routes: Vec::new(),
        extra_gold: 0,
        saved_ap: 0.0,
    };
    for (item, &count) in &needs {
        expansion.visit(item, count, &[], &mut details);
    }
    let crafts = expansion.craft_steps(&mut details);
    let mut purchases = Vec::new();
    let catalysts = quantity(&expansion.missing, CATALYST);
    if catalysts > 0 && config["buyChipCatalyst"] != false {
        let certs = catalysts * CATALYST_PRICE;
        let count = catalysts.min(quantity(&stock, CERTIFICATE) / CATALYST_PRICE);
        let total = count * CATALYST_PRICE;
        if count > 0 {
            purchases.push(json!({
                "itemId": CATALYST, "name": catalog.name(CATALYST), "goodId": CATALYST_GOOD, "count": count,
                "priceItemId": CERTIFICATE, "priceName": catalog.name(CERTIFICATE),
                "unitPrice": CATALYST_PRICE, "totalPrice": total,
            }));
        }
        details.push(format!(
            "需芯片助剂 {catalysts} 个，合计 {certs} 采购凭证，现有凭证能买 {count} 个"
        ));
        expansion.missing.insert(CATALYST.into(), catalysts - count);
        expansion.visit(CERTIFICATE, certs, &[], &mut details);
    }
    let total_gold = gold + expansion.extra_gold;
    add(&mut expansion.demand, GOLD, total_gold);
    add(
        &mut expansion.missing,
        GOLD,
        total_gold - quantity(&stock, GOLD),
    );
    let mut resources = Vec::new();
    let mut stock_target = Vec::new();
    let mut farm = Items::new();
    let mut gaps = 0;
    for (item, &required) in &expansion.demand {
        let id = item.as_str();
        let kind = match id {
            GOLD => "gold",
            CERTIFICATE => "certificate",
            _ => "material",
        };
        let owned = quantity(&stock, item);
        let missing = quantity(&expansion.missing, item);
        let name = catalog.name(item);
        let sources = if id == GOLD {
            &[][..]
        } else {
            drops.sources(id)
        };
        let can_craft = catalog.formulas.contains_key(id);
        let gap = if missing == 0 || (id == CATALYST && config["buyChipCatalyst"] != false) {
            "none"
        } else if can_craft && !drops.index.contains_key(id) {
            "synth"
        } else {
            "gap"
        };
        let mut note = String::new();
        if gap == "gap" {
            gaps += 1;
            if !sources.is_empty() {
                stock_target.push(json!({"itemId": item, "count": owned + missing}));
                add(&mut farm, item, missing);
            } else {
                note = match id {
                    GOLD => "龙门币不自动刷取".into(),
                    CATALYST => "采购凭证购买规划已关闭".into(),
                    _ if can_craft && !expansion.expand => "已关闭合成展开".into(),
                    _ => drops
                        .index
                        .get(id)
                        .map(|s| s.unavailable())
                        .unwrap_or_else(|| "无可刷来源".into()),
                };
            }
        } else if gap == "synth" {
            note = "需要合成，未展开配方".into();
        }
        if gap != "none" || (id == GOLD && required > 0) {
            let reason = if note.is_empty() {
                String::new()
            } else {
                format!("，{note}")
            };
            details.push(format!(
                "{name} 需 {required}，已有 {owned}，缺 {missing}{reason}"
            ));
        }
        resources.push(json!({
            "kind": kind, "itemId": item, "name": name, "required": required,
            "owned": owned, "missing": missing, "craftable": can_craft, "sources": sources,
            "gapKind": gap, "note": note,
        }));
    }
    if exp > 0 {
        let owned: i64 = catalog
            .cards
            .iter()
            .map(|(id, gain)| quantity(&stock, id) * gain)
            .sum();
        let missing = (exp - owned).max(0);
        if missing > 0 {
            gaps += 1
        }
        details.push(format!(
            "升级需 {exp} 经验，作战记录可提供 {owned}，还缺 {missing}，不自动刷取"
        ));
        resources.push(json!({
            "kind": "exp", "itemId": null, "name": "经验值", "required": exp, "owned": owned,
            "missing": missing, "craftable": false, "sources": [],
            "gapKind": if missing > 0 { "gap" } else { "none" },
        }));
    }
    let acquisition = drops.acquisition(catalog, &farm, limit, &mut details);
    let total = goals.goals.len();
    let stages = acquisition.stages.len();
    let battles = acquisition.battles;
    let ap = acquisition.ap;
    let saved = expansion.saved_ap.round() as i64;
    if strategy == "min-ap" {
        details.push(format!(
            "逐项比较刷取与合成，预计节省 {saved} 理智，合成龙门币单列"
        ));
    } else {
        details.push("有直接掉落的材料优先刷取".into());
    }
    let summary = format!("养成规划 {total} 个目标，{met} 个已达标，缺 {gaps} 项资源，推荐 {stages} 关（约 {battles} 场 / {ap} 理智）");
    let plan = json!({
        "goals": targets, "resources": resources, "stockTarget": stock_target, "stages": acquisition.stages,
        "crafts": crafts, "acquisition": acquisition.steps, "strategy": strategy, "routes": expansion.routes,
        "availability": {
            "weekday": drops.weekday, "includeDaily": config["includeDailyStages"] == true,
            "includeActivities": config["includeActivities"] != false, "respectOpenDays": config["respectOpenDays"] != false,
        },
        "purchases": purchases, "estimated": { "battles": battles, "ap": ap, "savedAp": saved },
        "warnings": goals.notes,
    });
    Ok((plan, details, summary))
}
