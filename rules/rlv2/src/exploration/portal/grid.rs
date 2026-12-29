mod domain;
mod layout;
mod planning;
mod route;

use domain::deferred_story;
pub use domain::repair_duel_node;
pub(crate) use domain::{
    complete_domain_node, enter, finish_duel_node, is_portal, leave, resolve_scene_node, variation,
};
use layout::{contains_key, random_index, refresh_blind_spot};
pub(crate) use layout::{portal_family_available, require_new_portal_layout, resolve_target};
use planning::{has_node_index, reveal_walkable};
pub use planning::reveal_walkable_from_cursor;
pub use route::{empty_step, move_to, read_step_zero};
pub(crate) use route::{leave_if_exhausted, move_and_battle_start};

use crate::{cursor_node, CursorNode, push};
use crate::rogue_6_bands as bands;
use crate::random::{draw, keyed};
use crate::event_kind::{
    BATTLE_BOSS, BATTLE_ELITE, BATTLE_NORMAL, BATTLE_SHOP, DUEL, EMERGENCY_AID,
    EMPTY_GLADE, INCIDENT, PORTAL, RAIN_VIEW, RESIDENT, REST, SACRIFICE, SECRET_SHOP, SHOP,
    TUNNEL, VISIBLE_END, VISIBLE_PATH, WISH,
};
use crate::scrap;
use crate::map::rogue_6::{
    position as template_position, rogue_6_portal_templates, Rogue6Construction,
};
use dtnext_rules_core::random::{SeededRng, RandomSource};
use dtnext_rules_core::prelude::*;
use crate::common::{self, RunState};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

mod effects;
use effects::{dynamics, quest};
pub(crate) use quest::{grid_quest_choice, grid_quest_choice_available};
pub(crate) use dynamics::{
    initialize_zone_dynamics, is_wandering_resident, settle_resident_victory,
};

const PORTAL_PATH: &[&str] = &["rlv2", "run", "gridPortal"];

const CHOICE_TELEPORT: i64 = 7;
const CHOICE_SCRAP_PAY_SHOW: i64 = 27;

const GRID_NOT_REACHED: i64 = 0;
const GRID_RECURSIVE: i64 = 1;
const GRID_FINISHED: i64 = 2;

fn is_shop(kind: i64) -> bool {
    matches!(kind, SHOP | BATTLE_SHOP | SECRET_SHOP | EMERGENCY_AID)
}

fn is_battle(kind: i64) -> bool {
    matches!(
        kind,
        BATTLE_NORMAL | BATTLE_ELITE | BATTLE_BOSS | RESIDENT | DUEL
    )
}

fn is_initially_lit(kind: i64) -> bool {
    matches!(kind, BATTLE_BOSS | TUNNEL | RAIN_VIEW)
}

fn is_map_initially_visible(kind: i64) -> bool {
    kind == EMPTY_GLADE || is_initially_lit(kind)
}

fn is_revisitable(kind: i64) -> bool {
    matches!(
        kind,
        SHOP | BATTLE_SHOP | SECRET_SHOP | EMERGENCY_AID | EMPTY_GLADE | VISIBLE_END | VISIBLE_PATH | TUNNEL
    )
}

struct MovePlan {
    route: Vec<String>,
    zone: i64,
    map_key: String,
    module_key: String,
    origin: String,
    destination: Value,
    tunnel_exit: Option<String>,
    base_kind: i64,
    kind: i64,
    wandering_resident: bool,
    stage: Option<String>,
    remaining_ap: i64,
    covered_stage: Option<Value>,
    vehicle: Option<VehicleMove>,
    hidden_before: BTreeSet<String>,
}

impl MovePlan {
    fn destination_id(&self) -> &str {
        self.route.last().expect("validated grid route")
    }

    fn opens_event(&self) -> bool {
        !matches!(self.kind, EMPTY_GLADE | TUNNEL | RAIN_VIEW)
    }
}

struct VehicleMove {
    inst_id: String,
    destination: String,
    cost: i64,
    change_kind: Option<i64>,
    random: bool,
}

fn node_index(position: &Value) -> Option<i64> {
    crate::map::NodeCoord::parse(position)?.index()
}

fn node_kind(map_node: &Value, grid_node: &Value) -> Option<i64> {
    grid_node["content"]["kind"].as_i64()
        .or_else(|| map_node.field_i64("type"))
}

/// An unforgeable, transaction-local result of the grid path validator.
pub(crate) struct GridLanding<'a> {
    plan: &'a MovePlan,
}

impl GridLanding<'_> {
    pub(crate) fn zone(&self) -> i64 { self.plan.zone }
    pub(crate) fn id(&self) -> &str { self.plan.destination_id() }
    pub(crate) fn position(&self) -> &Value { &self.plan.destination }
    pub(crate) fn kind(&self) -> i64 { self.plan.kind }
    pub(crate) fn stage(&self) -> Option<&str> { self.plan.stage.as_deref() }
    pub(crate) fn replaces_kind(&self) -> bool {
        self.plan.vehicle.as_ref().is_some_and(|vehicle| vehicle.change_kind.is_some())
    }
}

fn watchtower_ap(pkg: &Package) -> Option<i64> {
    let detail = pkg.rogue_detail("rogue_6")?;
    let node = pkg.enum_name("enum__Torappu_RoguelikeEventType", RAIN_VIEW)?;
    crate::content::relic_buffs(pkg, "rogue_6", "rogue_6_feature_light")?
        .into_iter()
        .find_map(|effect| {
            if effect.key != "node_finish_reward"
                || effect.text("node").as_deref() != Some(node)
                || effect.num("per_node") != Some(1.0)
            {
                return None;
            }
            let id = effect.text("id")?;
            if id != "rogue_6_ap"
                || crate::content::roguelike_item_type(&detail, &id) != Some("SPECIAL_ZONE_AP")
            {
                return None;
            }
            let count = effect.num("count")?;
            (count.is_finite() && count > 0.0 && count.fract() == 0.0).then_some(count as i64)
        })
}

mod arrival;
mod traversal;

struct GridRoute<'a> {
    pkg: &'a crate::Context<'a>,
    plan: &'a MovePlan,
    now: i64,
    last: &'a str,
    landing: &'a str,
    ordinary_zone: bool,
    weather: crate::rogue_6_effects::Weather,
}

struct RouteDraft<'a> {
    state: &'a mut PlayerState,
    current: Value,
    map: Value,
    changed: BTreeSet<String>,
}

impl MovePlan {
    fn path(&self) -> impl Iterator<Item = &String> {
        self.route.iter().chain(self.tunnel_exit.iter())
    }

    fn path_without_origin(&self) -> impl Iterator<Item = &String> {
        self.path().filter(move |id| *id != &self.origin)
    }

    fn newly_revealed<'a>(&'a self, map: &'a Value) -> impl Iterator<Item = String> + 'a {
        self.hidden_before
            .iter()
            .filter(move |id| {
                map["zones"][&self.map_key]["nodes"][*id]["visibility"].as_i64() == Some(0)
            })
            .cloned()
    }
}
