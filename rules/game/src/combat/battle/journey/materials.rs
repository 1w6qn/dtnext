// 先预留全部直接费用，以免合成和升级重复使用同一份材料。
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::item::Resource;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use dtnext_rules_core::character;
use crate::char_ops::{self, UpgradeTarget};
use crate::{equip, RewardBundle, WorkshopFormula};
use crate::battle::{self, GOLD_ID};

struct Sources(BTreeMap<String,Vec<String>>);

fn drop_index(package: &Package) -> Sources {
    let mut map = BTreeMap::<String,BTreeSet<(i64,String)>>::new();
    for (key,row) in package.indexed_records(STAGE_TABLE,STAGES_CONTAINER) {
        let Ok(id) = std::str::from_utf8(key) else { continue };
        let Some(ap) = row.i64("ApCost") else { continue };
        if row.bool("IsStoryOnly") == Some(true) || ap <= 0 {continue}
        let zone = row.str("ZoneId").unwrap_or("");
        let kind = row.enum_name("StageType", dtnext_data::enums::STAGE_TYPE);
        if !(zone.starts_with("main_") || matches!(kind,Some("MAIN"|"DAILY"))) {continue}
        let Some(info) = row.table("StageDropInfo") else {continue};
        for entry in info.records("DisplayDetailRewards") {
            if !matches!(entry.enum_name("DropType", dtnext_data::enums::STAGE_DROP_TYPE),
                Some("NORMAL" | "SPECIAL" | "ADDITIONAL")) {continue}
            if let Some(item) = entry.nonempty_str("Id") {
                map.entry(item.into()).or_default().insert((ap,id.into()));
            }
        }
    }
    Sources(map.into_iter().map(|(item,rows)| {
        (item,rows.into_iter().map(|(_,id)| id).collect())
    }).collect())
}

struct Goal<'a> {
    state: &'a mut PlayerState,
    package: &'a Package,
    now: i64,
    formulas: &'a HashMap<String, WorkshopFormula>,
    sources: BTreeMap<String,Vec<String>>,
}

impl Goal<'_> {
    fn available(&mut self, item: &str) -> Vec<String> {
        if let Some(cached) = self.sources.get(item) {return cached.clone()}
        let index = self.package.cached_projection(|| drop_index(self.package));
        let mut rows = Vec::new();
        for id in index.0.get(item).into_iter().flatten() {
            // Show the native catalogue, not a server drop probability. Exclude
            // locked and time-gated entries and items removed by event overrides.
            let Some((stage, None)) = battle::resolve_player_stage_at(self.state,self.package,id,self.now) else {continue};
            if !stage.drop_entries.iter().any(|entry| entry.item_id == item && entry.occ_percent != 5)
                || !battle::stage_conditions_satisfied(self.state,&stage.unlock_conditions)
                || !crate::open_server::v3::resource_zone_available(self.state,self.package,&stage.zone_id,self.now)
                || stage.is_campaign() {continue}
            rows.push(id.clone());
            if rows.len() == 4 {break}
        }
        self.sources.insert(item.to_owned(),rows.clone());
        rows
    }

    fn balance(&mut self, id: &str) -> i64 {
        Resource::material(id,id==GOLD_ID).balance(self.state).max(0)
    }

    fn cost(&mut self, costs: &[RewardBundle]) -> Option<Vec<Value>> {
        let mut need = BTreeMap::<String,i64>::new();
        for item in costs.iter().filter(|c| c.count > 0) {
            let key = if item.item_type == "GOLD" {GOLD_ID.to_string()} else {item.id.clone()};
            let n = need.entry(key).or_default();
            *n = n.checked_add(item.count)?;
        }
        let mut free = BTreeMap::<String,i64>::new();
        for (id,&n) in &need {free.insert(id.clone(),(self.balance(id)-n).max(0));}
        let mut rows = Vec::new();
        let mut next_batches = vec![];
        for (id,required) in need {
            let held = self.balance(&id);
            let missing = (required-held).max(0);
            let mut best = 0;
            let mut picked = String::new();
            let mut inputs = BTreeMap::<String,i64>::new();
            let mut batch = BTreeMap::<String,i64>::new();
            let mut locked = false;
            if missing > 0 {
                let mut recipes = self.formulas.values().filter(|f| f.item_id == id && f.count > 0)
                    .collect::<Vec<_>>();
                recipes.sort_by_key(|f| &f.formula_id);
                for formula in recipes {
                    if !crate::formula_unlocked(self.state, formula) {locked = true; continue}
                    let mut per = BTreeMap::<String,i64>::new();
                    for input in formula.costs.iter().filter(|i| i.count > 0) {
                        let key = if input.ty == crate::construction::ITEM_TYPE_GOLD {GOLD_ID} else {&input.id};
                        let x = per.entry(key.into()).or_default();
                        *x = x.checked_add(input.count)?;
                    }
                    if formula.gold_cost > 0 {
                        let gold = per.entry(GOLD_ID.into()).or_default();
                        *gold = gold.checked_add(formula.gold_cost)?;
                    }
                    if per.is_empty() || per.contains_key(&id) {continue}
                    let mut times = 1+(missing-1)/formula.count;
                    for (material,&count) in &per {
                        let left = free.entry(material.clone()).or_insert_with(|| {
                            Resource::material(material,material == GOLD_ID).balance(self.state).max(0)
                        });
                        times = times.min(*left/count);
                    }
                    let made = times.checked_mul(formula.count)?;
                    if made < best || (made == best && !picked.is_empty()) {continue}
                    best = made;
                    picked = formula.formula_id.clone();
                    inputs = per.iter().filter(|_| times > 0).map(|(k,n)| (k.clone(),n*times)).collect();
                    batch = per;
                }
            }
            for (key,n) in &inputs { *free.get_mut(key)? -= *n; }
            let left = (missing-best).max(0);
            let stages = if left > 0 {self.available(&id)} else {vec![]};
            if left > 0 && !batch.is_empty() { next_batches.push((rows.len(),batch)); }
            rows.push(json!({"id":id,"need":required,"owned":held,"craft":best,"left":left,
                "formula":picked,"inputs":inputs,"locked":locked && best==0,"stages":stages}));
        }
        // 完成可合成批次的材料预留后再展示缺口。下一批的提示互为备选。
        for (row,recipe) in next_batches {
            let mut ingredients = Vec::new();
            for (id,per) in recipe {
                let missing = per.saturating_sub(*free.get(&id)?);
                if missing <= 0 {continue}
                let stages = self.available(&id);
                ingredients.push(json!({"id":id,"missing":missing,"stages":stages}));
            }
            rows[row]["nextInputs"] = Value::Array(ingredients);
        }
        Some(rows)
    }
}

pub fn target(
    state: &mut PlayerState, package: &Package, now: i64, instance: i64,
) -> Option<Value> {
    let operator = character::char_row(state, instance)?;
    let profile = character::ProfileRow::active(operator)?;
    let base = profile.base_id.to_string();
    let active = profile.id().to_owned();
    let mut choices = Vec::new();
    if !crate::special_operator::is_special_operator(package, &base) {
        let grade = character::grade(operator);
        let grade_blocker = |required: (i64, i64)| {
            (grade < required).then(|| {
                let (phase, level) = required;
                if level > 1 { format!("需精英 {phase} 等级 {level}") } else { format!("需精英 {phase}") }
            })
        };
        let current = operator.get_i64("mainSkillLvl").unwrap_or(1).max(1);
        let limit = package.character(&base)
            .and_then(|r| r.list("AllSkillLvlup")).map(|v| v.len() as i64 + 1).unwrap_or(1);
        let mut prior = Vec::new();
        for level in current.saturating_add(1)..=limit.min(20) {
            let Some(plan) = char_ops::skill_upgrade_plan(package, &base, current, level) else { continue };
            let blockers = grade_blocker(plan.required_grade).into_iter().collect();
            if level == limit {
                prior.clone_from(&plan.costs);
            }
            choices.push(("level", UpgradeTarget {
                id: String::new(), level, costs: plan.costs, blockers,
            }));
        }
        let skills = profile.skills().unwrap_or_default();
        let equipment = equip::Equipment::read(operator, &profile);
        let training = state.object_rows(&["building", "roomSlots"]).into_iter().flatten()
            .filter(|(_, room)| room.get_str("roomId").as_deref() == Some("TRAINING"))
            .filter_map(|(_, room)| room.get_i64("level"))
            .max().unwrap_or_default();
        for (index, skill) in skills.iter().enumerate() {
            let Some(id) = skill["skillId"].as_str() else { continue };
            let current_spec = skill["specializeLevel"].i64_or_zero().clamp(0, 3);
            let mut sum = prior.clone();
            for level in (current_spec + 1)..=3 {
                let Some(spec) = crate::spec_cond(package, &active, index as i64, level) else { break };
                char_ops::merge_costs(&mut sum, spec.costs);
                let mut blockers = Vec::new();
                if current < limit { blockers.push(format!("含普通技能升至 {limit} 级所需材料")); }
                blockers.extend(grade_blocker(spec.required_grade));
                if skill["unlock"] == 0 { blockers.push("技能未解锁".into()); }
                if training < level { blockers.push(format!("需 {level} 级训练室")); }
                choices.push(("mastery", UpgradeTarget {
                    id: id.to_owned(), level, costs: sum.clone(), blockers,
                }));
            }
        }
        let modules = equip::upgrade_targets(state, package, &base, &active, &equipment);
        choices.extend(modules.into_iter().map(|target| ("module", target)));
    }
    let workshop = crate::workshop_synth::WorkshopCatalog::load(package);
    let mut plan = Goal { state, package, now, formulas: &workshop.formulas, sources: BTreeMap::new() };
    let goals: Vec<_> = choices.into_iter().take(48).map(|(kind, target)| {
        json!({
            "kind": kind, "id": target.id, "to": target.level,
            "blockers": target.blockers, "costs": plan.cost(&target.costs),
        })
    }).collect();
    Some(json!({"serverTime":now,"contentHash":package.content_hash,"instance":instance,
        "base":base,"active":active,"goals":goals}))
}
