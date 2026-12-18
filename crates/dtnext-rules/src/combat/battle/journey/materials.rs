//! A target reserves all direct costs before looking at recipes, so an ingredient cannot be
//! double spent on another material or used both as a fee and as a direct upgrade payment.
use dtnext_rules_core::item::Resource;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use super::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use dtnext_rules_core::character;
use crate::{char_ops, CharCostItem, WorkshopFormula};
use crate::battle::{self, GOLD_ID};

struct Sources(BTreeMap<String,Vec<String>>);

fn drop_index(package: &Package) -> Sources {
    let mut map = BTreeMap::<String,BTreeSet<(i64,String)>>::new();
    for (key,row) in package.indexed_records(STAGE_TABLE,STAGES_CONTAINER) {
        let Ok(id) = std::str::from_utf8(key) else { continue };
        let ap = row.i64("ApCost").unwrap_or(0);
        if row.bool("IsStoryOnly") == Some(true) || ap <= 0 {continue}
        let zone = row.str("ZoneId").unwrap_or("");
        let kind = package.enum_name("enum__Torappu_StageType",row.i64("StageType").unwrap_or(0));
        if !(zone.starts_with("main_") || matches!(kind,Some("MAIN"|"DAILY"))) {continue}
        let Some(info) = row.table("StageDropInfo") else {continue};
        for entry in info.records("DisplayDetailRewards") {
            if !matches!(entry.i64("DropType"),Some(2|3|4)) {continue}
            if let Some(item) = entry.str("Id").filter(|s| !s.is_empty()) {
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
            // Do not show a locked or time-gated source as farmable. Temporary replacements
            // must still contain this item as a repeatable drop, not just as a first reward.
            let Some((stage, None)) = battle::resolve_player_stage_at(self.state,self.package,id,self.now) else {continue};
            if !stage.drop_entries.iter().any(|entry| entry.item_id == item
                && battle::drop_chance(entry.drop_type, entry.occ_percent) > 0)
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

    fn cost(&mut self, costs: &[CharCostItem]) -> Option<Vec<Value>> {
        let mut need = BTreeMap::<String,i64>::new();
        for item in costs.iter().filter(|c| c.count > 0) {
            let key = if item.ty == "GOLD" {GOLD_ID.to_string()} else {item.id.clone()};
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
        // Only show deficits after ALL currently craftable batches have reserved their inputs.
        // Each next-batch hint is an alternative; it never reserves the same future material twice.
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
    formulas: &HashMap<String,WorkshopFormula>,
) -> Option<Value> {
    let operator = character::char_object(state,instance)?;
    let base = character::char_id_of(&operator)?;
    let (active,_,profile) = character::active_profile(&operator)?;
    let mut choices = Vec::new();
    if !crate::special_operator::is_special_operator(package,&base) {
        let phase = character::char_i64(&operator,"evolvePhase").unwrap_or(0);
        let current = character::char_i64(&operator,"mainSkillLvl").unwrap_or(1).max(1);
        let limit = package.record(CHARACTER_TABLE,CHARS_CONTAINER,&base)
            .and_then(|r| r.list("AllSkillLvlup")).map(|v| v.len() as i64 + 1).unwrap_or(1);
        let mut prior = vec![];
        for to in current.saturating_add(1)..=limit.min(20) {
            let Some(plan) = char_ops::skill_upgrade_plan(package,&base,current,to) else {continue};
            let need = plan.phase_needs.iter().map(|(_,n)| *n).max().unwrap_or(0);
            let mut blockers = vec![];
            if phase < need {blockers.push(format!("需精英 {need}"));}
            if to == limit {prior = plan.costs.clone();}
            choices.push(("level",String::new(),to,plan.costs,blockers));
        }
        let training = state.get(&["building","roomSlots"]).and_then(|v| {
            v.as_object()?.values().filter(|v| v["roomId"] == "TRAINING")
                .filter_map(|v| v["level"].as_i64()).max()
        }).unwrap_or_default();
        for (i,skill) in profile.get("skills").and_then(Value::as_array).into_iter().flatten().enumerate() {
            let Some(id) = skill["skillId"].as_str() else {continue};
            let current_spec = skill["specializeLevel"].as_i64().unwrap_or(0).clamp(0,3);
            let mut sum = prior.clone();
            for to in (current_spec+1)..=3 {
                let Some(spec) = crate::spec_cond(package,&active,i as i64,to) else {break};
                char_ops::merge_costs(&mut sum,spec.costs.into_iter());
                let mut blockers = vec![];
                if current < limit {blockers.push(format!("含普通技能升至 {limit} 级所需材料"));}
                if phase < spec.phase_need {blockers.push(format!("需精英 {}",spec.phase_need));}
                if skill["unlock"] == 0 {blockers.push("技能未解锁".into());}
                if training < to {blockers.push(format!("需 {to} 级训练室"));}
                choices.push(("mastery",id.to_owned(),to,sum.clone(),blockers));
            }
        }
        for (id,to,costs,blockers) in crate::equip::upgrade_targets(state,package,&operator,&active) {
            choices.push(("module",id,to,costs,blockers));
        }
    }
    let mut goals = vec![];
    let mut plan = Goal{state,package,now,formulas,sources:BTreeMap::new()};
    for (kind,id,to,costs,blockers) in choices.into_iter().take(48) {
        goals.push(json!({"kind":kind,"id":id,"to":to,"blockers":blockers,"costs":plan.cost(&costs)}));
    }
    Some(json!({"serverTime":now,"contentHash":package.content_hash,"instance":instance,
        "base":base,"active":active,"goals":goals}))
}
