//! Navigation capabilities selected by the topic profile.
//! Each hook has a fixed position inside the shared transaction.
use crate::rlv2::common::RunSection;
use super::*;
use crate::rlv2::runtime::profile::Topic;
#[path = "columns.rs"]
mod columns;
use columns::{rogue_1, rogue_2, rogue_3, rogue_4, rogue_5};






mod rogue_6 {
    use super::*;

    use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};

    pub(super) const RULES: ExplorationRules = ExplorationRules {
        later: NextFloorRules { enter_grid: Some(enter_grid), ..NextFloorRules::BASE },
        map: &map::WALKABLE,
        movement: MovementRules {
            resident_is_battle: true, hidden_duel_is_scene: true, ..MovementRules::BASE
        },
        exit: ExitRules {
            chase: rogue_6_mechanics::take_hunt_clear,
            recall: |state, current, zone| {
                if !(1000..1004).contains(&zone) { return Ok(false); }
                rogue_6_mechanics::take_recall(state, current)
            },
            ..ExitRules::BASE
        },
        node: NodeRules {
            extra_shop: |kind| matches!(kind, mercenary::NODE | shop::ROGUE_6_SCRAP_SHOP),
            shop: shop_override, before_stock, scene: scene_id, filter_scene, before_queue,
            rest_heal: true, ..NodeRules::BASE
        },
        portal: PortalRules { blocked_return: "请先完成黑潭当前节点", hunt: Some(HuntRules { waiting: rogue_6_mechanics::hunt_waiting, start: start_hunt }), ..PortalRules::BASE },
        ..ExplorationRules::BASE
    };
    fn enter_grid(f: &mut NextFloor<'_, '_, '_>) -> RuleResult<Vec<Value>> {
        let (state, pkg, current, player) = (&mut *f.state, f.pkg, &mut *f.current, &mut *f.player);
        let (zone, next_zone, now, theme, map_seed, quiet_room, node_type) =
            (f.source_zone, f.entry.next_zone, f.now, f.theme, f.seed, f.quiet_room, f.node_type);
        let (recalled, chased) = (f.entry.recalled, f.entry.chased);
        let remain = current["module"]["gridZone"]["stepRemain"].i64_or_zero().max(0);
        let unlocked = super::development::run_unlocked(state);
        if !chased && matches!(node_type, Some(8_388_608 | 16_777_216)) {
            let hp = native_growth::linked(pkg,theme,unlocked.as_ref(),&current["game"],Growth::PassageMaxHp,None);
            add_hp(player, "max", hp);
            add_hp(player, "current", hp);
        }
        let extra = if quiet_room {
            0
        } else if chased {
            -1
        } else if node_type == Some(16_777_216) {
            remain
        } else {
            let hope = player["property"]["population"]["max"].i64_or_zero();
            player["property"]["population"]["max"] = json!(hope.saturating_add(remain));
            run_counter_add(state, &["hopeGained"], remain);
            0
        };
        super::rogue_6_difficulty::apply_floor_toll(pkg, current, player);
        let mut pushes = scrap::on_new_floor(state, pkg, current, now)?;
        super::rogue_6_relics::triggers::finish_cache(state, pkg, current, player, now, &mut pushes)?;
        if !recalled {
            super::rogue_6_relic_archive::record_floor_clear(state, pkg, current, zone);
            pushes.extend(super::expedition::on_new_floor(state, pkg, current, player, now)?);
        }
        player["cursor"] = super::rogue_6_mechanics::enter_floor(state, pkg, current, next_zone, now, map_seed, extra, recalled, chased, &mut pushes)?;
        let entered = player["cursor"]["zone"].i64_or_zero();
        let id = current["map"]["zones"][entered.to_string()]["id"].str_or_empty();
        let id = if recalled && id == "zone_4" { "zone_4_1" } else { id }.to_owned();
        let same_region = recalled && id != "zone_4_1";
        pushes.extend(super::rogue_6_relics::triggers::enter_floor(
            state, pkg, current, player, &id, same_region, now,
        )?);
        state.save_part(RunSection::Inventory, &current["inventory"])?;
        if super::rogue_6_bands::on_enter_floor(state, pkg, current, player, entered, recalled, now)? {
            state.save_part(RunSection::Troop, &current["troop"])?;
        }
        if !recalled {
            super::monthly::record_completed_grid_zone(state, pkg, current, zone)?;
            super::training::pass_zone(state, current, zone)?;
            if zone > 0 {
                super::collection::pass_zone(state, pkg, now)?;
            }
        }
        run_counter_add(state, &["passedZones"], 1);
        player["state"] = json!("WAIT_MOVE");
        Ok(pushes)
    }


    fn shop_override(v: &mut NodeVisit<'_, '_, '_>, closed: bool) -> RuleResult<Option<Value>> {
        let previous = if !closed {
            crate::ext::ext_get(v.state, &["rlv2","run","scrapShops",&v.landing.zone_key,&v.landing.index])
        } else { None };
        if v.landing.kind != mercenary::NODE {
            return Ok(previous);
        }
        shop::build_employ_shop(v.state, v.pkg, v.detail, v.current, v.landing.zone, &v.landing.node, v.index, previous).map(Some)
    }
    fn before_stock(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult {
        shop::require_rogue_6_merchant_stock(v.landing.kind)
    }
    fn duel_scene(v: &NodeVisit<'_, '_, '_>) -> Option<&'static str> {
        if v.landing.kind != event_kind::DUEL {
            return None;
        }
        match v.landing.node["stage"].as_str() {
            Some("ro6_duel_1") => Some("scene_ro6_sala1_enter"),
            Some("ro6_duel_2") => Some("scene_ro6_sala2_enter"),
            _ => None,
        }
    }
    fn scene_id(v: &mut NodeVisit<'_, '_, '_>) -> RuleResult<Option<String>> {
        let scene = rogue_6_mechanics::fifth_floor_scene(v.state, v.landing.zone, &v.landing.index)?
            .map(str::to_owned)
            .or_else(|| rogue_6_story::stage_scene(v.state, v.pkg, v.detail, v.current, &v.landing.node, v.landing.kind));
        Ok(scene.or_else(|| duel_scene(v).map(str::to_owned)))
    }
    fn before_queue(v: &mut NodeVisit<'_, '_, '_>, event: &Value) -> RuleResult {
        if event["type"] == "SCENE" && duel_scene(v).is_some_and(|id| event["content"]["scene"]["id"] == id) {
            // 同一坐标若随后打赢，原战斗收据会由 training::node 去重。
            super::super::training::node(v.state, v.current, v.landing.zone, &v.landing.index, "DUEL")?;
        }
        Ok(())
    }
    fn filter_scene(v: &mut NodeVisit<'_, '_, '_>, scene: &mut Value) -> RuleResult {
        rogue_6_difficulty::project_exit_choices(v.pkg, v.current, scene);
        v.project_scene_cursor();
        rogue_6_story::filter_options(v.state, v.detail, v.current, scene, v.now);
        if let Some(choices) = scene["choices"].as_object_mut() {
            for (id, enabled) in choices {
                if let Some(allowed) = super::portal::grid_quest_choice_available(
                    v.pkg, v.current, &v.current["player"], id,
                ) {
                    *enabled = json!(i64::from(allowed));
                }
            }
        }
        Ok(())
    }

    fn start_hunt(
        state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, stage_id: &str, squad: &Value, battle_id: &str,
    ) -> RuleResult {
        rogue_6_mechanics::start_hunt(state, now, stage_id, Some(battle_id))?;
        mercenary::record_squad(state, squad)?;
        rogue_6_battle::prepare(state, pkg, squad)?;
        crate::rlv2::battle::record_battle_squad(state, pkg, squad)
    }
}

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
    pub(super) fn reward_seed(&mut self, theme: &str, purpose: &str) -> RuleResult<u64> {
        let p = self.landing;
        let visit = super::visit_key(&self.current["player"], p.zone, p.x, p.y, true);
        Ok(crate::rlv2::random::RunRandom::load(self.state)?.derive(crate::rlv2::random::RngDomain::Reward, &[theme, &visit, purpose]))
    }
    pub(super) fn scene_seed(&mut self, theme:&str, purpose:&str)->RuleResult<u64> {
        let visit=crate::rlv2::exploration::visit_key(&self.current["player"],self.landing.zone,self.landing.x,self.landing.y,true);
        Ok(crate::rlv2::random::RunRandom::load(self.state)?.derive(crate::rlv2::random::RngDomain::Scene,&[theme,&visit,purpose]))
    }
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

pub(in crate::rlv2) mod landing {
    use crate::rlv2::exploration::*;
    use map::{NodeCoord, ZoneGraph};

    #[derive(Clone, Copy, Eq, PartialEq)]
    pub(in crate::rlv2) enum LandingIntent {
        Scene,
        Battle,
    }

    enum Route {
        Column { from: Value, entry_x: i64 },
        Grid,
    }

    /// Resolved destination shared by both public movement endpoints. Collections
    /// and actions still use the original client event kinds and coordinates.
    pub(in crate::rlv2) struct LandingPlan {
        pub(in crate::rlv2) zone: i64,
        pub(in crate::rlv2) zone_key: String,
        pub(in crate::rlv2) index: String,
        pub(in crate::rlv2) x: i64,
        pub(in crate::rlv2) y: i64,
        pub(in crate::rlv2) node: Value,
        pub(in crate::rlv2) kind: i64,
        pub(in crate::rlv2) public_kind: i64,
        pub(in crate::rlv2) public_stage: Option<String>,
        pub(in crate::rlv2) truth_stage: Option<String>,
        pub(in crate::rlv2) sky: bool,
        pub(in crate::rlv2) stage_zone: i64,
        intent: LandingIntent,
        route: Route,
        portal_entry: Option<(String, Value)>,
    }

    pub(in crate::rlv2) struct LandingCost {
        pub(in crate::rlv2) key_spend: Option<RouteKeySpend>,
        pub(in crate::rlv2) key_edge: bool,
        pub(in crate::rlv2) module_before_visit: Option<Value>,
    }

    pub(in crate::rlv2) fn plan_landing(
        state: &mut PlayerState,
        _pkg: &Package,
        current: &Value,
        theme: &str,
        to: &Value,
        intent: LandingIntent,
    ) -> RuleResult<LandingPlan> {
        resolve_landing(state, current, theme, to, intent, None)
    }

    /// A grid proof can only be constructed after the route, movement resource and
    /// terminal were validated by the grid driver; callers cannot skip column edges.
    pub(in crate::rlv2) fn plan_grid_landing(
        state: &mut PlayerState,
        current: &Value,
        target: crate::rlv2::portal::GridLanding<'_>,
        intent: LandingIntent,
    ) -> RuleResult<LandingPlan> {
        let theme = current["game"]["theme"].as_str().or_bad_request("缺少当前主题")?;
        resolve_landing(state, current, theme, target.position(), intent, Some(&target))
    }

    fn resolve_landing(
        state: &mut PlayerState,
        current: &Value,
        theme: &str,
        to: &Value,
        intent: LandingIntent,
        grid: Option<&crate::rlv2::portal::GridLanding<'_>>,
    ) -> RuleResult<LandingPlan> {
        let topology = map::topology(theme).or_bad_request("缺少当前主题的地图驱动")?;
        let profile = policy::require(theme)?;
        let rules = &profile.movement;
        RuleError::reject_if((topology == map::MapTopology::WalkableGrid) != grid.is_some(),"当前主题不支持这条移动入口")?;
        let player = current.get("player").or_bad_request("当前没有进行中的集成战略对局")?;
        RuleError::reject_if(player.field_str("state") != Some("WAIT_MOVE"), "当前不处于可移动状态")?;
        RuleError::reject_if(!common::pending_slice(player).is_empty(), "当前还有未处理的事件")?;
        let zone = player["cursor"]["zone"].as_i64().filter(|zone| *zone > 0)
            .or_bad_request("当前不在地图层")?;
        let (Some(x), Some(y)) = (to.field_i64("x"), to.field_i64("y")) else {
            return Err(RuleError::bad_request("目标坐标不完整"));
        };
        let zone_key = zone.to_string();
        let zone_map = &current["map"]["zones"][&zone_key];
        let nodes = zone_map["nodes"].as_object().or_bad_request("当前层地图不存在")?;
        let graph = ZoneGraph::new(nodes);
        let portal_zone = zone_map.field_str("id").is_some_and(|id| id.starts_with("zone_s_"));
        let (index, node): (String, Value) = if let Some(grid) = grid {
            RuleError::reject_if(zone != grid.zone(), "当前网格区域已改变")?;
            let index = grid.id();
            let node = nodes.get(index).filter(|node| node_position_is(node, x, y))
                .or_bad_request("目标网格节点不存在")?;
            (index.to_owned(), node.clone())
        } else {
            graph.at(NodeCoord::new(x,y)).map(|(id, node)| (id.clone(), node.clone())).or_bad_request("目标节点不存在")?
        };
        let mut node = node;
        if let Some(grid) = grid {
            node["type"] = json!(grid.kind());
            node["visibility"] = json!(0);
            if let Some(stage) = grid.stage() {
                node["stage"] = json!(stage);
            } else if grid.replaces_kind() {
                if let Some(fields) = node.as_object_mut() {
                    fields.remove("stage");
                }
            }
        }
        let public_kind = node.field_i64("type").unwrap_or(0);
        let public_stage = node.field_str("stage").map(str::to_owned);
        let (kind, truth_stage) = if grid.is_some() {
            (public_kind, None)
        } else {
            truth_node(state, &zone_key, &index).unwrap_or((public_kind, None))
        };
        use crate::rlv2::event_kind::{DUEL, RESIDENT};
        let base_battle = (kind | public_kind) & 0b111 != 0;
        let hidden = node.field_i64("visibility") == Some(HIDE_BATTLE);
        match intent {
            LandingIntent::Scene => RuleError::reject_if(
                base_battle || (hidden && !portal_zone && !(rules.hidden_duel_is_scene && kind == DUEL)),
                "目标节点需要开战，请使用 /rlv2/moveAndBattleStart",
            )?,
            LandingIntent::Battle => {
                let duel = rules.duel_is_battle && [kind, public_kind].contains(&DUEL);
                let resident = rules.resident_is_battle && [kind, public_kind].contains(&RESIDENT);
                RuleError::reject_if(!(base_battle || duel || resident || hidden), "目标节点不是战斗节点")?;
            }
        }
        let sky = profile.portal.branch.as_ref().is_some_and(|branch| (branch.contains)(current, zone));
        let stage_zone = if intent == LandingIntent::Battle && zone_map["type"] == "SP" {
            profile.portal.branch.as_ref().and_then(|branch| (branch.origin)(state))
                .or_else(|| crate::ext::ext_get(state, &["rlv2", "portal", "hidden", &zone_key])
                    .and_then(|origin| origin.field_i64("returnZone")))
                .unwrap_or(zone)
        } else { zone };
        let (route, portal_entry) = if grid.is_some() {
            // Origin movement has been proved by the grid. Preserve the event-node
            // first-entry rule previously enforced by the column adapter.
            RuleError::reject_if(node.get("fts").is_some(), "目标节点已经过")?;
            (Route::Grid, None)
        } else {
            let entry_x = graph.left().unwrap_or(x);
            let from = &player["cursor"]["position"];
            let portal_entry = if intent == LandingIntent::Scene && portal_zone && from.is_null() && x > entry_x {
                graph.at(NodeCoord::new(entry_x,0))
                    .map(|(id, node)| (id.clone(), node["pos"].clone()))
            } else { None };
            let reach_from = portal_entry.as_ref().map(|(_, pos)| pos).unwrap_or(from).clone();
            (Route::Column { from: reach_from, entry_x }, portal_entry)
        };
        Ok(LandingPlan {
            zone, zone_key, index, x, y, node, kind, public_kind, public_stage, truth_stage,
            sky, stage_zone, intent, route, portal_entry,
        })
    }

    impl LandingPlan {
        pub(in crate::rlv2) fn begin(
            &self,
            state: &mut PlayerState,
            pkg: &Package,
            theme: &str,
            detail: &Record<'_>,
            current: &mut Value,
            now: i64,
        ) -> RuleResult<LandingCost> {
            let profile = policy::require(theme)?;
            let rules = &profile.movement;
            let (key_edge, vertical_key) = match &self.route {
                Route::Column { from, entry_x } if !self.sky => {
                    let nodes = current["map"]["zones"][&self.zone_key]["nodes"].as_object()
                        .or_bad_request("当前层地图不存在")?;
                    let locked = check_reachable(nodes, from, self.x, self.y, *entry_x, (rules.vertical)(pkg, current))?;
                    let same_column = NodeCoord::parse(from).is_some_and(|origin| origin.x == self.x);
                    (locked, locked && same_column)
                }
                _ => (false, false),
            };
            (rules.check_move)(current)?;
            let key_spend = if key_edge {
                let surcharge = if vertical_key { (rules.vertical_key_surcharge)(pkg, current) } else { 0 };
                spend_route_key(state, pkg, theme, detail, current, surcharge)?
            } else { None };
            let module_before_visit = (self.intent == LandingIntent::Battle)
                .then(|| current.get("module").cloned()).flatten();
            (rules.commit_move)(
                state, pkg, current, self, key_spend.is_some(), self.intent == LandingIntent::Scene, now,
            )?;
            if let Some(branch) = profile.portal.branch.as_ref() {
                (branch.visit)(state, pkg, current, self.zone, &self.index, self.intent == LandingIntent::Battle)?;
            }
            Ok(LandingCost { key_spend, key_edge, module_before_visit })
        }

        /// Stage-sensitive special handlers still receive their effective map, but a
        /// legal grid traversal never has to fabricate a link from its earlier cell.
        pub(in crate::rlv2) fn apply_grid_projection(&self, current: &mut Value) {
            if matches!(self.route, Route::Grid) {
                current["map"]["zones"][&self.zone_key]["nodes"][&self.index] = self.node.clone();
            }
        }

        pub(in crate::rlv2) fn project_node(
            &self, map: &mut Value, now: i64, battle_stage: Option<&str>,
        ) -> RuleResult {
            let nodes = map["zones"][&self.zone_key]["nodes"].as_object_mut().or_bad_request("当前层地图不存在")?;
            if let Some((id, _)) = &self.portal_entry {
                let entry = nodes.get_mut(id).or_bad_request("传送区域入口节点不存在")?;
                if entry.get("fts").is_none() {
                    entry["fts"] = json!(now);
                }
            }
            let node = nodes.get_mut(&self.index).or_bad_request("目标节点不存在")?;
            if matches!(self.route, Route::Grid) {
                *node = self.node.clone();
            }
            if let Some(stage) = battle_stage {
                node["stage"] = json!(stage);
                node["fts"] = json!(now);
                if node.get("visibility").is_some() {
                    node["visibility"] = json!(0);
                }
                if self.kind & 0b111 != 0 || self.kind == crate::rlv2::event_kind::DUEL {
                    node["type"] = json!(self.kind);
                }
            } else {
                if node.get("fts").is_none() {
                    node["fts"] = json!(now);
                }
                if node.get("visibility").is_some() {
                    node["visibility"] = json!(0);
                    node["type"] = json!(self.kind);
                }
            }
            Ok(())
        }

        pub(in crate::rlv2) fn reveal(
            &self, state: &mut PlayerState, pkg: &Package, theme: &str, raw_vision: i64, map: &mut Value,
        ) -> RuleResult {
            let minimum = if self.intent == LandingIntent::Battle { 2 } else { 1 };
            let span = vision_distance(pkg, theme, raw_vision).map_or(minimum, |distance| distance.max(minimum));
            let columns = sight_columns(map, &self.zone_key, self.x, span);
            recompute_fog(state, &self.zone_key, map, &columns, Some(&NodeCoord::new(self.x,self.y).position())).map(|_| ())
        }

        pub(in crate::rlv2) fn install_cursor(&self, player: &mut Value) {
            let mut trace = player.field_array("trace").cloned().unwrap_or_default();
            if let Some((_, position)) = &self.portal_entry {
                trace.push(json!({"zone":self.zone,"position":position}));
            }
            let cursor = json!({"zone":self.zone,"position":NodeCoord::new(self.x,self.y).position()});
            trace.push(cursor.clone());
            player["state"] = json!("PENDING");
            player["cursor"] = cursor;
            player["trace"] = json!(trace);
        }
    }
}

pub(in crate::rlv2) mod zone_flow {
    use crate::rlv2::exploration::*;

    pub(in crate::rlv2) enum ZoneFlow {
        Stay,
        Returned,
        Resume(Value),
        Enter(FloorEntry),
    }

    /// What happens after the current node resolves. Gameplay effects and queue
    /// publication stay at their existing phase in the event reducer.
    pub(in crate::rlv2) struct FloorEntry {
        pub(in crate::rlv2) next_zone: i64,
        pub(in crate::rlv2) recalled: bool,
        pub(in crate::rlv2) chased: bool,
        pub(in crate::rlv2) replacing_source: bool,
        pub(in crate::rlv2) retained: bool,
        topology: map::MapTopology,
        source_zone: i64,
        source_map_key: String,
    }

    impl FloorEntry {
        pub(in crate::rlv2) fn is_grid(&self) -> bool {
            self.topology == map::MapTopology::WalkableGrid
        }

        pub(in crate::rlv2) fn generate_columns(
            &self, state: &mut PlayerState, pkg: &Package, theme: &str, seed: u64,
        ) -> RuleResult<(Value, Option<Value>)> {
            RuleError::internal_if(self.is_grid(), "网格区不能以列布局生成")?;
            if self.retained {
                return Ok((json!({"zones":{}}), None));
            }
            let floor = if self.replacing_source { self.source_zone } else { self.next_zone };
            generate_run_zone_inner(state, pkg, theme, floor, seed, self.replacing_source)
        }

        pub(in crate::rlv2) fn install_columns(
            &self, state: &mut PlayerState, current: &mut Value, player: &mut Value, generated: &Value,
        ) -> RuleResult {
            RuleError::internal_if(self.is_grid(), "网格区不能以列布局安装")?;
            if self.replacing_source {
                let key = self.source_map_key.as_str();
                let replacement = &generated["zones"][key]["nodes"];
                // A frenzy replacement reuses the wire zone key. Remove old node
                // fields explicitly so a delta consumer does not retain stale data.
                if let Some(nodes) = current["map"]["zones"][key]["nodes"].as_object() {
                    for (index, node) in nodes {
                        let path = ["rlv2", "current", "map", "zones", key, "nodes", index.as_str()];
                        if replacement.get(index).is_none() {
                            state.remove_value_with_delta(&path)?;
                        } else if let Some(fields) = node.as_object() {
                            for field in fields.keys().filter(|field| replacement[index].get(*field).is_none()) {
                                state.remove_value_with_delta(&[
                                    "rlv2", "current", "map", "zones", key, "nodes", index, field,
                                ])?;
                            }
                        }
                    }
                }
                crate::ext::ext_remove(state, &["rlv2", "truth", key])?;
            }
            let mut map = current.get("map").cloned().unwrap_or_else(|| json!({"zones":{}}));
            crate::rlv2::choice::merge_generated_zones(&mut map, generated);
            current["map"] = map;
            player["cursor"] = json!({"zone":self.next_zone,"position":null});
            Ok(())
        }
    }

    /// Called under the existing scene/battle reward transaction. Keeps special
    /// exits and same-region recalls distinct from ordinary floor advancement.
    pub(in crate::rlv2) fn advance_zone_flow(
        state: &mut PlayerState,
        pkg: &Package,
        theme: &str,
        current: &mut Value,
        player: &mut Value,
        quiet_room: bool,
    ) -> RuleResult<ZoneFlow> {
        use crate::rlv2::event_kind::{BATTLE_BOSS, VISIBLE_END, VISIBLE_PATH};
        let rules = &policy::require(theme)?.exit;
        let Some(cursor) = crate::rlv2::choice::cursor_node(current) else { return Ok(ZoneFlow::Stay) };
        let topology = map::topology(theme).or_bad_request("缺少当前主题的地图驱动")?;
        let map_key = cursor.zone_key;
        let x = cursor.x;
        let kind = cursor.node.field_i64("type");
        let beaten_boss = kind == Some(BATTLE_BOSS) && cursor.node["zone_end"] == true;
        let zone = player["cursor"]["zone"].as_i64().or_internal("离开节点时玩家游标缺少区域编号")?;
        let mut chased = false;
        match topology {
            map::MapTopology::WalkableGrid => {
                if crate::rlv2::portal::in_grid_portal(state, zone) {
                    return Ok(ZoneFlow::Stay);
                }
                chased = (rules.chase)(state, zone)?;
                if !quiet_room && !chased && !beaten_boss && !matches!(kind, Some(VISIBLE_END | VISIBLE_PATH)) {
                    return Ok(ZoneFlow::Stay);
                }
            }
            map::MapTopology::DirectedColumns => {
                let end = current["map"]["zones"][&map_key]["nodes"].object_values()
                    .filter_map(node_pos_x).max().unwrap_or(x);
                if x < end {
                    return Ok(ZoneFlow::Stay);
                }
            }
        }
        if crate::rlv2::portal::leave_hidden(state, pkg, current, player, zone)? {
            return Ok(ZoneFlow::Returned);
        }
        let map_id = current["map"]["zones"][&map_key].field_str("id").unwrap_or_default();
        if map_id.starts_with("zone_s_") {
            (rules.traced_return)(state);
            let origin = crate::rlv2::portal::trace_origin(player, zone)
                .or_bad_request("传送区域缺少返回位置")?;
            player["cursor"] = origin;
            return Ok(ZoneFlow::Returned);
        }
        let replacing_source = (rules.replacement)(map_id);
        let recalled = topology == map::MapTopology::WalkableGrid && (rules.recall)(state, current, zone)?;
        let Some(next_zone) = map::next_main_floor(theme, current, zone, recalled, replacing_source) else {
            return Ok(ZoneFlow::Stay);
        };
        let target = topology.zone_index(next_zone).or_internal("目标区域编号溢出")?;
        let retained = if recalled || replacing_source {
            None
        } else {
            saved_floor_cursor(current, player, target, topology == map::MapTopology::WalkableGrid)?
        };
        if let Some(cursor) = retained.as_ref().filter(|cursor| cursor["position"].is_object()) {
            return Ok(ZoneFlow::Resume(cursor.clone()));
        }
        Ok(ZoneFlow::Enter(FloorEntry {
            next_zone, recalled, chased, replacing_source,
            retained: retained.is_some(), topology, source_zone: zone, source_map_key: map_key,
        }))
    }
}
