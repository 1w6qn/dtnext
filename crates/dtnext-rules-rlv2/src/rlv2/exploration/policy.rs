//! Navigation capabilities selected by the topic profile.
//! Each hook has a fixed position inside the shared transaction.
use super::*;
use crate::rlv2::runtime::profile::Topic;

#[path = "../rogue_1/navigation.rs"]
mod rogue_1;
#[path = "../rogue_2/navigation.rs"]
mod rogue_2;
#[path = "../rogue_3/navigation.rs"]
mod rogue_3;
#[path = "../rogue_4/navigation.rs"]
mod rogue_4;
#[path = "../rogue_5/navigation.rs"]
mod rogue_5;
#[path = "../rogue_6/navigation.rs"]
mod rogue_6;

pub(in crate::rlv2) const ROGUE_1: ExplorationRules = rogue_1::RULES;
pub(in crate::rlv2) const ROGUE_2: ExplorationRules = rogue_2::RULES;
pub(in crate::rlv2) const ROGUE_3: ExplorationRules = rogue_3::RULES;
pub(in crate::rlv2) const ROGUE_4: ExplorationRules = rogue_4::RULES;
pub(in crate::rlv2) const ROGUE_5: ExplorationRules = rogue_5::RULES;
pub(in crate::rlv2) const ROGUE_6: ExplorationRules = rogue_6::RULES;

pub(in crate::rlv2) fn for_theme(theme: &str) -> Option<&'static ExplorationRules> {
    Some(Topic::parse(theme)?.profile().exploration)
}
pub(in crate::rlv2) fn require(theme: &str) -> RuleResult<&'static ExplorationRules> {
    for_theme(theme).or_bad_request("缺少当前主题的地图能力")
}
pub(in crate::rlv2) use {rogue_1::rogue_1_next, rogue_3::rogue_3_next, rogue_4::rogue_4_next, rogue_5::rogue_5_next};

pub(super) fn predict_event(seq: i64) -> Value {
    json!({"index":format!("e_{seq}"),"type":"PREDICT","content":{"predict":{}}})
}

pub(in crate::rlv2) struct ExplorationRules {
    pub(super) first: FirstFloorRules,
    pub(super) movement: MovementRules,
    later: NextFloorRules,
    pub(in crate::rlv2) map: &'static map::MapDriver,
    pub(super) generation: GenerationRules,
    pub(super) exit: ExitRules,
    pub(super) node: NodeRules,
    pub(in crate::rlv2) portal: PortalRules,
}
impl ExplorationRules {
    const BASE: Self = Self {
        first: FirstFloorRules::BASE, movement: MovementRules::BASE, later: NextFloorRules::BASE,
        map: &map::LINEAR, generation: GenerationRules::BASE, exit: ExitRules::BASE, node: NodeRules::BASE, portal: PortalRules::BASE,
    };
}

type FirstHook = fn(&mut FirstFloor<'_, '_>) -> RuleResult;
pub(super) struct FirstFloorRules {
    pub(super) prepare: FirstHook,
    pub(super) on_cursor: FirstHook,
    pub(super) before_player: FirstHook,
    pub(super) after_player: FirstHook,
    pub(super) after_install: FirstHook,
    pub(super) predict: bool,
}
impl FirstFloorRules {
    const BASE: Self = Self {
        prepare: |_| Ok(()), on_cursor: |_| Ok(()), before_player: |_| Ok(()),
        after_player: |_| Ok(()), after_install: |_| Ok(()), predict: false,
    };
}

pub(super) struct FirstFloor<'a, 'p> {
    pub(super) state: &'a mut PlayerState,
    pub(super) pkg: &'a crate::Context<'p>,
    pub(super) current: &'a mut Value,
    pub(super) player: &'a mut Value,
    pub(super) map: &'a mut Value,
    pub(super) module: &'a mut Value,
    pub(super) now: i64,
    pub(super) seed: u64,
    pub(super) retained: bool,
}

type CheckMove = fn(&Value) -> RuleResult;
type CommitMove = fn(&mut PlayerState, &Package, &mut Value, &LandingPlan, bool, bool, i64) -> RuleResult;
type DebitKey = fn(&Package, &mut Value, &str, i64) -> RuleResult<Option<Option<RouteKeySpend>>>;

type Reroll = fn(&mut PlayerState, &Package, i64, &str, &str) -> RuleResult<bool>;

pub(super) struct MovementRules {
    pub(super) paint_fog: Option<fn(&mut Value, &Value) -> bool>,
    pub(super) project_revealed: fn(&mut Value, bool, i64),
    pub(super) reveal_before_entry: bool,
    pub(super) duel_is_battle: bool,
    pub(super) resident_is_battle: bool,
    pub(super) hidden_duel_is_scene: bool,
    pub(super) vertical: fn(&Package, &Value) -> bool,
    pub(super) check_move: CheckMove,
    pub(super) commit_move: CommitMove,
    pub(super) debit_key: DebitKey,
    pub(super) vertical_key_surcharge: fn(&Package, &Value) -> i64,
    pub(super) reroll: Option<Reroll>,
    pub(super) after_column_move: fn(&mut PlayerState, &Package) -> RuleResult,
    pub(super) unvisited_visibility: fn(&Value) -> i64,
}
impl MovementRules {
    const BASE: Self = Self {
        paint_fog: None, project_revealed: |_, _, _| {}, reveal_before_entry: false,
        duel_is_battle: true, resident_is_battle: false, hidden_duel_is_scene: false,
        vertical: |_, _| false, check_move: |_| Ok(()), commit_move: |_, _, _, _, _, _, _| Ok(()),
        debit_key: |_, _, _, _| Ok(None), vertical_key_surcharge: |_, _| 0, reroll: None, after_column_move: |_, _| Ok(()),
        unvisited_visibility: |_| 0,
    };
}
pub(super) struct MapDraft<'a> {
    pub(super) state: &'a mut PlayerState,
    pub(super) pkg: &'a Package,
    pub(super) theme: &'a str,
    pub(super) zone: i64,
    pub(super) seed: u64,
    pub(super) config: &'a map::RunMapConfig,
    pub(super) pool: Option<&'a RunPoolConfig>,
    pub(super) replacing: bool,
}
pub(super) struct GeneratedFloor {
    pub(super) map: Value,
    pub(super) truth: Option<Value>,
    /// A fixed investigation supplies its own eligible content pools.
    pub(super) fixed: bool,
}
type OverrideMap = fn(&mut MapDraft<'_>) -> RuleResult<Option<GeneratedFloor>>;
type FinalizeMap = fn(&mut MapDraft<'_>, &mut GeneratedFloor) -> RuleResult;
pub(super) struct GenerationRules {
    pub(super) generate: OverrideMap,
    pub(super) finalize: FinalizeMap,
}
impl GenerationRules {
    const BASE: Self = Self { generate: |_| Ok(None), finalize: |_, _| Ok(()) };
}

type ConsumeChase = fn(&mut PlayerState, i64) -> RuleResult<bool>;
type ConsumeRecall = fn(&mut PlayerState, &mut Value, i64) -> RuleResult<bool>;
pub(super) struct ExitRules {
    pub(super) chase: ConsumeChase,
    pub(super) recall: ConsumeRecall,
    pub(super) replacement: fn(&str) -> bool,
    pub(super) traced_return: fn(&mut PlayerState),
}
impl ExitRules {
    const BASE: Self = Self {
        chase: |_, _| Ok(false), recall: |_, _, _| Ok(false),
        replacement: |_| false, traced_return: |_| {},
    };
}

type NextHook = fn(&mut NextFloor<'_, '_, '_>) -> RuleResult;
type PrepareColumns = fn(&mut NextFloor<'_, '_, '_>, &mut Value, Option<&mut Value>) -> RuleResult;
type ContinueFloor = fn(&mut NextFloor<'_, '_, '_>) -> RuleResult<FloorContinuation>;
type EnterGrid = fn(&mut NextFloor<'_, '_, '_>) -> RuleResult<Vec<Value>>;
type BeforeLeave = fn(&mut PlayerState, &crate::Context<'_>, &Record<'_>, &mut Value, &mut Value, i64, &str, i64) -> RuleResult<BeforeZoneFlow>;

struct NextFloorRules {
    before_leave: BeforeLeave,
    prepare_columns: PrepareColumns,
    after_columns: NextHook,
    continuation: ContinueFloor,
    enter_grid: Option<EnterGrid>,
    count_passed_on_leaving: bool,
}
impl NextFloorRules {
    const BASE: Self = Self {
        before_leave: |_, _, _, _, _, _, _, _| Ok(BeforeZoneFlow::default()),
        prepare_columns: |_, _, _| Ok(()), after_columns: |_| Ok(()),
        continuation: |_| Ok(FloorContinuation::default()), enter_grid: None,
        count_passed_on_leaving: false,
    };
}

#[derive(Default)]
pub(in crate::rlv2) struct BeforeZoneFlow {
    pub redirected: bool,
    pub pushes: Vec<Value>,
}
pub(in crate::rlv2) fn before_zone_flow(
    state: &mut PlayerState, pkg: &crate::Context<'_>, theme: &str, detail: &Record<'_>,
    current: &mut Value, player: &mut Value, zone: i64, index: &str, now: i64,
) -> RuleResult<BeforeZoneFlow> {
    (require(theme)?.later.before_leave)(state, pkg, detail, current, player, zone, index, now)
}

pub(in crate::rlv2) struct NextFloor<'a, 'p, 'd> {
    pub state: &'a mut PlayerState,
    pub pkg: &'a crate::Context<'p>,
    pub theme: &'a str,
    pub detail: &'a Record<'d>,
    pub current: &'a mut Value,
    pub player: &'a mut Value,
    pub entry: &'a FloorEntry,
    pub source_zone: i64,
    pub node_type: Option<i64>,
    pub now: i64,
    pub seed: u64,
    pub quiet_room: bool,
    pub pool: Option<&'a RunPoolConfig>,
}

#[derive(Default)]
pub(in crate::rlv2) struct FloorContinuation {
    pub events: Vec<Value>,
    pub pushes: Vec<Value>,
}
impl FloorContinuation {
    pub(in crate::rlv2) fn next_state(&self) -> &'static str {
        if self.events.is_empty() { "WAIT_MOVE" } else { "PENDING" }
    }
}
impl NextFloor<'_, '_, '_> {
    pub(in crate::rlv2) fn prepare_columns(&mut self, generated: &mut Value, truth: Option<&mut Value>) -> RuleResult {
        (require(self.theme)?.later.prepare_columns)(self, generated, truth)
    }
    pub(in crate::rlv2) fn after_columns(&mut self) -> RuleResult {
        (require(self.theme)?.later.after_columns)(self)?;
        if self.source_zone > 0 && self.entry.next_zone != self.source_zone
            && !self.entry.replacing_source && !self.entry.recalled
        {
            monthly::transit_completed(
                self.state, self.pkg, self.current, self.source_zone, self.entry.next_zone, self.now,
            )?;
        }
        Ok(())
    }
    pub(in crate::rlv2) fn count_passed_on_leaving(&self) -> bool {
        for_theme(self.theme).is_some_and(|rules| rules.later.count_passed_on_leaving)
    }
    pub(in crate::rlv2) fn continuation(&mut self) -> RuleResult<FloorContinuation> {
        (require(self.theme)?.later.continuation)(self)
    }
    pub(in crate::rlv2) fn enter_grid(&mut self) -> RuleResult<Vec<Value>> {
        let enter = require(self.theme)?.later.enter_grid.or_internal("缺少网格进层能力")?;
        enter(self)
    }
}

/// Inputs travel together because hooks run on the same validated landing, before any protocol publish.
pub(super) struct NodeVisit<'a, 'p, 'd> {
    pub(super) state: &'a mut PlayerState,
    pub(super) pkg: &'a crate::Context<'p>,
    pub(super) detail: &'a Record<'d>,
    pub(super) current: &'a mut Value,
    pub(super) landing: &'a LandingPlan,
    pub(super) pool: Option<&'a RunPoolConfig>,
    pub(super) key_spend: Option<RouteKeySpend>,
    pub(super) key_edge: bool,
    pub(super) now: i64,
    pub(super) index: i64,
}
impl NodeVisit<'_, '_, '_> {
    pub(super) fn first_visit(&self) -> bool {
        self.landing.node.get("fts").is_none()
    }
    pub(super) fn project_scene_cursor(&mut self) {
        let pos = self.landing.node.get("pos").cloned()
            .unwrap_or_else(|| json!({"x":self.landing.x,"y":self.landing.y}));
        self.current["player"]["cursor"] = json!({"zone":self.landing.zone,"position":pos});
    }
}

type NodeHook = fn(&mut NodeVisit<'_, '_, '_>) -> RuleResult;
type NodeEvent = fn(&mut NodeVisit<'_, '_, '_>) -> RuleResult<Option<Value>>;
type NodeScene = fn(&mut NodeVisit<'_, '_, '_>) -> RuleResult<Option<String>>;
type NodeSection = fn(&mut NodeVisit<'_, '_, '_>, &mut Value) -> RuleResult;
type BeforeQueue = fn(&mut NodeVisit<'_, '_, '_>, &Value) -> RuleResult;
type ShopOverride = fn(&mut NodeVisit<'_, '_, '_>, bool) -> RuleResult<Option<Value>>;

pub(super) struct NodeRules {
    pub(super) enter: NodeHook,
    pub(super) custom_event: NodeEvent,
    pub(super) scene: NodeScene,
    pub(super) filter_scene: NodeSection,
    pub(super) before_queue: BeforeQueue,
    pub(super) after_queue: NodeHook,
    pub(super) after_projection: NodeHook,
    pub(super) after_reveal: NodeHook,
    pub(super) before_save_player: NodeSection,
    pub(super) after_save: NodeHook,
    pub(super) save_changed_inventory: bool,
    pub(super) rest_heal: bool,
    pub(super) extra_shop: fn(i64) -> bool,
    pub(super) shop: ShopOverride,
    pub(super) before_stock: NodeHook,
    pub(super) after_stock: NodeSection,
    pub(super) withdraw: &'static str,
    pub(super) refresh: &'static str,
}
impl NodeRules {
    const BASE: Self = Self {
        enter: |_| Ok(()), custom_event: |_| Ok(None), scene: |_| Ok(None), filter_scene: |_, _| Ok(()),
        before_queue: |_, _| Ok(()), after_queue: |_| Ok(()), after_projection: |_| Ok(()),
        after_reveal: |_| Ok(()), before_save_player: |_, _| Ok(()), after_save: |_| Ok(()),
        save_changed_inventory: false, rest_heal: false, extra_shop: |_| false, shop: |_, _| Ok(None),
        before_stock: |_| Ok(()), after_stock: |_, _| Ok(()), withdraw: "fee_add", refresh: "direct",
    };
}

type SpecialReturn = fn(&mut PlayerState, &crate::Context<'_>, i64, &mut Value, &mut Value) -> RuleResult;
type HiddenReturn = fn(&mut PlayerState, &Package, &mut Value, &mut Value) -> RuleResult;
pub(in crate::rlv2) struct BranchRules {
    pub(in crate::rlv2) contains: fn(&Value, i64) -> bool,
    pub(in crate::rlv2) origin: fn(&mut PlayerState) -> Option<i64>,
    pub(in crate::rlv2) scene: fn(&mut PlayerState, i64, &str) -> Option<String>,
    pub(in crate::rlv2) visit: fn(&mut PlayerState, &Package, &mut Value, i64, &str, bool) -> RuleResult,
}

type HuntStart = fn(&mut PlayerState, &crate::Context<'_>, i64, &str, &Value, &str) -> RuleResult;

pub(in crate::rlv2) struct HuntRules {
    pub(in crate::rlv2) waiting: fn(&mut PlayerState) -> bool,
    pub(in crate::rlv2) start: HuntStart,
}
pub(in crate::rlv2) struct PortalRules {
    pub(in crate::rlv2) blocked_return: &'static str,
    pub(in crate::rlv2) after_special: SpecialReturn,
    pub(in crate::rlv2) hidden_alias: fn(&str) -> bool,
    pub(in crate::rlv2) after_hidden: HiddenReturn,
    pub(in crate::rlv2) hidden_destination: fn(&str) -> Option<String>,
    pub(in crate::rlv2) hunt: Option<HuntRules>,
    pub(in crate::rlv2) branch: Option<BranchRules>,
}
impl PortalRules {
    const BASE: Self = Self {
        blocked_return: "请先完成隐藏区域当前节点", after_special: |_, _, _, _, _| Ok(()),
        hidden_alias: |_| false, after_hidden: |_, _, _, _| Ok(()), hidden_destination: |_| None, hunt: None, branch: None,
    };
}
