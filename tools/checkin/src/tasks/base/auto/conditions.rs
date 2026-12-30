use super::{amount, array, text, Operator, Plan, Room};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

impl Operator {
    fn faction(&self, faction: &Value) -> bool {
        match text(&faction["field"]) {
            "" => true,
            "tag" => array(&self.meta["tags"]).contains(&faction["id"]),
            field => self.meta[field] == faction["id"],
        }
    }

    pub(super) fn matches(&self, filter: &Value) -> bool {
        filter.is_null()
            || (!self.meta.is_null()
                && ["profession", "position", "subProfessionId"]
                    .into_iter()
                    .all(|key| filter[key].is_null() || self.meta[key] == filter[key])
                && ["isWorkPlatform", "isSpChar"]
                    .into_iter()
                    .all(|key| filter[key] != true || self.meta[key] == true)
                && self.faction(&filter["faction"])
                && filter["moraleBelow"]
                    .as_f64()
                    .map_or(true, |limit| self.mood() < limit))
    }
}

fn yes(condition: bool) -> f64 {
    if condition {
        1.0
    } else {
        0.0
    }
}

pub(super) fn units(n: f64, condition: &Value) -> f64 {
    if let Some(minimum) = condition["atLeast"].as_f64() {
        return yes(n >= minimum);
    }
    let cap = condition["maxCount"].as_f64().unwrap_or(f64::INFINITY);
    (n / amount(&condition["per"]).max(1.0))
        .floor()
        .clamp(0.0, cap)
}

pub(super) struct View<'a> {
    pub plan: &'a Plan,
    pub room: &'a Room,
    pub staff: &'a [usize],
    pub complete: bool,
    pub order_limit_bonus: f64,
    pub lines: Option<f64>,
}

impl<'a> View<'a> {
    pub(super) fn new(plan: &'a Plan, room: &'a Room, staff: &'a [usize], complete: bool) -> Self {
        Self {
            plan,
            room,
            staff,
            complete,
            order_limit_bonus: 0.0,
            lines: None,
        }
    }

    fn count(&self, owner: usize, condition: &Value) -> f64 {
        let scope = text(&condition["scope"]);
        if scope != "room" && !self.complete {
            return 0.0;
        }
        let mut seen = HashSet::new();
        let mut add = |staff: &[usize]| {
            for &id in staff {
                let op = &self.plan.roster[id];
                if condition["excludeSelf"] == true && id == owner {
                    continue;
                }
                if !condition["operatorId"].is_null() && condition["operatorId"] != op.id {
                    continue;
                }
                if !condition["operatorName"].is_null()
                    && condition["operatorName"] != op.meta["name"]
                {
                    continue;
                }
                if op.matches(&condition["filter"]) && op.faction(&condition["faction"]) {
                    seen.insert(id);
                }
            }
        };
        if scope == "room" {
            add(self.staff);
        } else {
            let facility = condition["facility"].as_str().unwrap_or(self.room.kind);
            for (room, staff) in self.plan.rooms.iter().zip(&self.plan.assignments) {
                if scope == "base" {
                    if array(&condition["excludeFacilities"])
                        .iter()
                        .any(|v| v == room.kind)
                    {
                        continue;
                    }
                } else if room.kind != facility
                    || (condition["excludeRoomSelf"] == true && room.slot == self.room.slot)
                {
                    continue;
                }
                add(staff);
            }
        }
        let count = seen.len() as f64;
        if condition["kind"] == "count" {
            units(count, condition)
        } else if condition["absent"] == true {
            yes(count == 0.0)
        } else {
            yes(count >= condition["minCount"].as_f64().unwrap_or(1.0))
        }
    }

    fn categories(&self, condition: &Value) -> f64 {
        let category = &condition["category"];
        let count = |staff: &[usize]| {
            let aliases: Vec<_> = staff
                .iter()
                .flat_map(|&id| self.plan.roster[id].effects())
                .filter(|e| e["type"] == "skill-category-alias" && e["aliasTo"] == *category)
                .flat_map(|e| array(&e["aliasFrom"]))
                .collect();
            staff
                .iter()
                .flat_map(|&i| &self.plan.roster[i].buffs)
                .filter(|(_, buff)| {
                    buff["skillCategory"] == *category || aliases.contains(&&buff["skillCategory"])
                })
                .count()
        };
        let n = if !self.complete {
            if condition["scope"] != "room" {
                return 0.0;
            }
            count(self.staff)
        } else {
            let kind = condition["facility"].as_str().unwrap_or(self.room.kind);
            self.plan
                .rooms
                .iter()
                .zip(&self.plan.assignments)
                .filter(|(room, _)| {
                    if condition["scope"] == "room" {
                        room.slot == self.room.slot
                    } else {
                        room.kind == kind
                    }
                })
                .map(|(_, staff)| count(staff))
                .sum()
        };
        units(n as f64, condition)
    }

    pub(super) fn multiplier(&self, owner: usize, effect: &Value) -> f64 {
        let condition = &effect["condition"];
        if condition.is_null() {
            return 1.0;
        }
        let kind = text(&condition["kind"]);
        let facility = text(&condition["facility"]);
        let rooms = self.plan.rooms.iter().filter(|room| room.kind == facility);
        let op = &self.plan.roster[owner];
        match kind {
            "count" | "requires" => self.count(owner, condition),
            "skillCategoryCount" => self.categories(condition),
            "roomLevel" | "tradeLevel" => self.room.level as f64,
            "orderLimitBonus" => units(self.order_limit_bonus, condition),
            "droneCapacity" => units(
                self.plan.skills["constants"]["initMaxLabor"]
                    .as_f64()
                    .filter(|&value| value > 0.0)
                    .unwrap_or(235.0),
                condition,
            ),
            "mood" | "moodGap" => {
                let mood = if self.complete { op.mood() } else { 24.0 };
                let value = if kind == "moodGap" { 24.0 - mood } else { mood };
                if condition["per"].is_number() {
                    return units(value, condition);
                }
                let threshold = amount(&condition["threshold"]);
                yes(match text(&condition["op"]) {
                    "gt" => value > threshold,
                    "gte" => value >= threshold,
                    "lt" => value < threshold,
                    _ => value <= threshold,
                })
            }
            "selfWarehouseCapacity" => {
                let capacity: f64 = op
                    .effects()
                    .filter(|e| e["type"] == "warehouse-capacity")
                    .map(|e| amount(&e["value"]) * self.multiplier(owner, e))
                    .sum();
                let below = capacity <= amount(&condition["threshold"]);
                if below == (condition["tier"] == "below") {
                    capacity
                } else {
                    0.0
                }
            }
            "trainingActive" if !self.complete => yes(self.room.kind == "TRAINING"
                && self.room.training.unwrap_or(!self.staff.is_empty())),
            "facilityCount" if !self.complete => yes(self.room.kind == facility),
            "productKinds" if !self.complete => {
                yes(self.room.kind == "MANUFACTURE" && !self.room.product.is_empty())
            }
            "productLines" => {
                let count = self.lines.unwrap_or_else(|| {
                    if self.complete {
                        self.plan
                            .rooms
                            .iter()
                            .filter(|r| {
                                r.kind == "MANUFACTURE" && condition["product"] == r.product
                            })
                            .count() as f64
                    } else {
                        yes(self.room.kind == "MANUFACTURE"
                            && condition["product"] == self.room.product)
                    }
                });
                units(count, condition)
            }
            _ if !self.complete => 0.0,
            "resourceCount" => units(
                self.plan
                    .resources
                    .get(text(&condition["resource"]))
                    .copied()
                    .unwrap_or_default(),
                condition,
            ),
            "facilityCount" => {
                rooms.count() as f64
                    + self
                        .plan
                        .facility_bonus
                        .get(facility)
                        .copied()
                        .unwrap_or_default()
            }
            "facilityLevelSum" | "dormLevel" => {
                let facility = if kind == "dormLevel" {
                    "DORMITORY"
                } else {
                    facility
                };
                let total: usize = self
                    .plan
                    .rooms
                    .iter()
                    .filter(|r| facility.is_empty() || r.kind == facility)
                    .map(|r| r.level)
                    .sum();
                (total as f64).min(condition["maxCount"].as_f64().unwrap_or(f64::INFINITY))
            }
            "facilityWithWorker" | "facilityWithCount" => {
                let minimum = condition["minCount"].as_u64().unwrap_or(1) as usize;
                let count = self
                    .plan
                    .rooms
                    .iter()
                    .zip(&self.plan.assignments)
                    .filter(|(r, staff)| {
                        (facility.is_empty() || r.kind == facility)
                            && staff
                                .iter()
                                .filter(|&&i| self.plan.roster[i].matches(&condition["filter"]))
                                .count()
                                >= minimum
                    })
                    .count();
                units(count as f64, condition)
            }
            "trainingActive" => yes(self
                .plan
                .rooms
                .iter()
                .zip(&self.plan.assignments)
                .any(|(r, staff)| r.kind == "TRAINING" && r.training.unwrap_or(!staff.is_empty()))),
            "hireSlots" => self
                .plan
                .rooms
                .iter()
                .filter(|room| room.kind == "HIRE")
                .map(|r| (r.level + 1).min(4) as f64 - yes(condition["excludeInitial"] == true))
                .sum(),
            "productKinds" => self
                .plan
                .rooms
                .iter()
                .filter(|r| r.kind == "MANUFACTURE" && !r.product.is_empty())
                .map(|r| &r.product)
                .collect::<HashSet<_>>()
                .len() as f64,
            _ => 0.0,
        }
    }
}

impl Plan {
    pub(super) fn aggregate(&mut self) {
        self.resources.clear();
        self.facility_bonus.clear();
        // 感知信息等资源可以继续转化为其他资源，按原排班器的三轮计算收敛。
        for pass in 0..4 {
            let (kind, field) = if pass == 3 {
                ("facility-count-bonus", "facility")
            } else {
                ("resource-gain", "resource")
            };
            let mut next = HashMap::new();
            for (room, staff) in self.rooms.iter().zip(&self.assignments) {
                let view = View::new(self, room, staff, true);
                for &id in staff {
                    let op = &self.roster[id];
                    if op.mood() <= 0.0 {
                        continue;
                    }
                    for effect in op.effects().filter(|e| e["type"] == kind) {
                        if let Some(key) = effect[field].as_str() {
                            *next.entry(key).or_insert(0.0) +=
                                amount(&effect["value"]) * view.multiplier(id, effect);
                        }
                    }
                }
            }
            if pass == 3 {
                self.facility_bonus = next;
            } else {
                self.resources = next;
            }
        }
    }
}
