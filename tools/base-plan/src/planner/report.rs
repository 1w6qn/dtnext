use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use serde::Serialize;
use serde_json::{Value, json};

use super::{Node, Options, Package, PlayerState, Shift};

pub(crate) struct SolvedPlan {
    pub start: i64,
    pub end: i64,
    pub configuration: Options,
    pub summary: Metrics,
    pub evaluated: usize,
    pub objective: i128,
    pub details: Option<Value>,
}

#[derive(Hash, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ShiftActions {
    pub actions_at_start: Vec<Value>,
    pub operations_at_end: Vec<Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Step {
    #[serde(flatten)]
    pub shift: Shift,
    pub staff_rooms_changed: usize,
    #[serde(flatten)]
    pub actions: Rc<ShiftActions>,
    #[serde(flatten)]
    pub details: Option<ShiftDetail>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ShiftDetail {
    pub net_lmd: i64,
    pub net_exp: i64,
    pub net_orundum: i64,
    pub gold_bars: i64,
    pub orundum_drones: i64,
    pub orundum_materials_spent: BTreeMap<String, i64>,
    pub deliver_at_end: Vec<Value>,
    pub drones_spent: i64,
    pub natural_drones_recovered: i64,
    pub drones_left: i64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Metrics {
    net_lmd: i64,
    net_exp: i64,
    net_orundum: i64,
    end_gold_bars: i64,
    drones_spent: i64,
    settlement_visits: i64,
    visits_with_actions: i64,
    staff_room_changes: i64,
    orundum_materials_spent: BTreeMap<String, i64>,
}

impl super::Model<'_> {
    /// 手工补记可使用在可排班房间内或空闲的干员，不能调走训练室等计划外房间的成员。
    pub(super) fn staff_classes(&self, opening: &PlayerState) -> BTreeMap<i64, String> {
        let mut state = opening.fork();
        let excluded: BTreeSet<_> = Self::staff_rosters(&mut state)
            .into_iter()
            .filter(|(slot, _)| !self.rooms.iter().any(|room| &room.id == slot))
            .flat_map(|(_, ids)| ids)
            .collect();
        state.object_keys(&["building", "chars"]).unwrap_or_default()
            .into_iter()
            .filter_map(|key| {
                let id = key.parse::<i64>().ok()?;
                if id <= 0 || excluded.contains(&id) { return None; }
                let ch = state.get_str(&["troop", "chars", &key, "charId"])?;
                let role = dtnext_rules_core::character::char_profession(self.package, &ch).unwrap_or_default();
                Some((id, role))
            }).collect()
    }
}

impl Node {
    pub(super) fn assigned_names(
        &self,
        snapshot: &PlayerState,
        package: &Package,
        selectable: impl Iterator<Item = i64>,
    ) -> BTreeMap<i64, String> {
        let mut state = snapshot.fork();
        let mut ids: BTreeSet<_> = self
            .steps
            .iter()
            .flat_map(|step| &step.actions.actions_at_start)
            .filter_map(|action| action["body"]["charInstIdList"].as_array())
            .flatten()
            .filter_map(Value::as_i64)
            .filter(|&id| id > 0)
            .collect();
        ids.extend(selectable);
        // 下岗人员不一定出现在任一进驻命令中。
        for roster in super::Model::staff_rosters(&mut state).values() {
            ids.extend(roster.iter().copied().filter(|&id| id > 0));
        }
        ids.into_iter()
            .filter_map(|id| {
                let character = state.get_str(&["troop", "chars", &id.to_string(), "charId"])?;
                let name = package
                    .record("character_table", "Characters", &character)
                    .and_then(|record| record.str("Name"))
                    .unwrap_or(&character)
                    .to_owned();
                Some((id, name))
            })
            .collect()
    }

    pub(super) fn metrics(&self) -> Metrics {
        let mut visits = BTreeSet::new();
        let mut settlement_visits = 0;
        let mut staff_room_changes = 0;
        for step in self.steps.iter() {
            if !step.actions.actions_at_start.is_empty() {
                visits.insert(step.shift.start);
            }
            if !step.actions.operations_at_end.is_empty() {
                visits.insert(step.shift.end);
            }
            settlement_visits += i64::from(step.shift.visit_at_end);
            staff_room_changes += step.staff_rooms_changed as i64;
        }
        Metrics {
            net_lmd: self.lmd,
            net_exp: self.exp,
            net_orundum: self.orundum,
            end_gold_bars: self.bars,
            drones_spent: self.drones,
            settlement_visits,
            visits_with_actions: visits.len() as i64,
            staff_room_changes,
            orundum_materials_spent: self.orundum_materials_spent.clone(),
        }
    }

    pub(super) fn json(&self, hours: i64) -> Value {
        self.period_json(hours * 3600)
    }

    pub(super) fn period_json(&self, seconds: i64) -> Value {
        let hours = seconds as f64 / 3600.;
        json!({
            "netLmd": self.lmd, "lmdPerDay": self.lmd as f64 * 24.0 / hours,
            "netExp": self.exp, "expPerDay": self.exp as f64 * 24.0 / hours,
            "netOrundum": self.orundum, "orundumMaterialsSpent": self.orundum_materials_spent,
            "endGoldBars": self.bars, "ordersDelivered": self.orders,
            "decisionActions": self.changes, "dronesSpent": self.drones,
            "workload": self.metrics(),
            "naturalDronesRecovered": self.recovered, "shifts": self.steps
        })
    }
}

impl Metrics {
    pub(crate) fn minus(&self, reference: &Self) -> Self {
        let totals = &self.orundum_materials_spent;
        let baseline = &reference.orundum_materials_spent;
        let materials: BTreeSet<_> = totals.keys().chain(baseline.keys()).collect();
        Self {
            net_lmd: self.net_lmd.saturating_sub(reference.net_lmd),
            net_exp: self.net_exp.saturating_sub(reference.net_exp),
            net_orundum: self.net_orundum.saturating_sub(reference.net_orundum),
            end_gold_bars: self.end_gold_bars.saturating_sub(reference.end_gold_bars),
            drones_spent: self.drones_spent.saturating_sub(reference.drones_spent),
            settlement_visits: self.settlement_visits.saturating_sub(reference.settlement_visits),
            visits_with_actions: self.visits_with_actions.saturating_sub(reference.visits_with_actions),
            staff_room_changes: self.staff_room_changes.saturating_sub(reference.staff_room_changes),
            orundum_materials_spent: materials
                .into_iter()
                .filter_map(|id| {
                    let delta = totals
                        .get(id)
                        .copied()
                        .unwrap_or(0)
                        .saturating_sub(baseline.get(id).copied().unwrap_or(0));
                    (delta != 0).then(|| (id.clone(), delta))
                })
                .collect(),
        }
    }
}
