//! Ordered pending events. The wire format stays as an array of client events;
//! admission and editing the array are deliberately separate from player state.
use dtnext_rules_core::prelude::*;
use super::profile::choice as selection;

/// Only newly emitted native events use this closed vocabulary. The queue stores
/// the original envelopes, including unknown types/fields from historical saves.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::rlv2) enum EventKind { None, GameInitModeRelic, GameInitTeam, GameInitRelic, GameInitGift, GameInitSupport, GameInitSupportMulti, GameInitRecruitSet, GameInitRecruit, GameInitExploreTool, GameInitEnd, Recruit, Battle, BattleReward, Scene, Shop, GameSettle, Dice, Sacrifice, Expedition, BattleShop, Predict, Alchemy, AlchemyReward, ChangeCopper, DrawCopper, UseStashedTicket, GildCopper }
impl EventKind {
    pub(in crate::rlv2) fn key(self)->&'static str { match self {
        Self::None => "NONE",
        Self::GameInitModeRelic => "GAME_INIT_MODE_RELIC",
        Self::GameInitTeam => "GAME_INIT_TEAM",
        Self::GameInitRelic => "GAME_INIT_RELIC",
        Self::GameInitGift => "GAME_INIT_GIFT",
        Self::GameInitSupport => "GAME_INIT_SUPPORT",
        Self::GameInitSupportMulti => "GAME_INIT_SUPPORT_MULTI",
        Self::GameInitRecruitSet => "GAME_INIT_RECRUIT_SET",
        Self::GameInitRecruit => "GAME_INIT_RECRUIT",
        Self::GameInitExploreTool => "GAME_INIT_EXPLORE_TOOL",
        Self::GameInitEnd => "GAME_INIT_END",
        Self::Recruit => "RECRUIT",
        Self::Battle => "BATTLE",
        Self::BattleReward => "BATTLE_REWARD",
        Self::Scene => "SCENE",
        Self::Shop => "SHOP",
        Self::GameSettle => "GAME_SETTLE",
        Self::Dice => "DICE",
        Self::Sacrifice => "SACRIFICE",
        Self::Expedition => "EXPEDITION",
        Self::BattleShop => "BATTLE_SHOP",
        Self::Predict => "PREDICT",
        Self::Alchemy => "ALCHEMY",
        Self::AlchemyReward => "ALCHEMY_REWARD",
        Self::ChangeCopper => "CHANGE_COPPER",
        Self::DrawCopper => "DRAW_COPPER",
        Self::UseStashedTicket => "USE_STASHED_TICKET",
        Self::GildCopper => "GILD_COPPER",
    }}
    pub(in crate::rlv2) fn read(event:&Value)->Option<Self>{
        Some(match event.field_str("type")?{
            "NONE" => Self::None,
            "GAME_INIT_MODE_RELIC" => Self::GameInitModeRelic,
            "GAME_INIT_TEAM" => Self::GameInitTeam,
            "GAME_INIT_RELIC" => Self::GameInitRelic,
            "GAME_INIT_GIFT" => Self::GameInitGift,
            "GAME_INIT_SUPPORT" => Self::GameInitSupport,
            "GAME_INIT_SUPPORT_MULTI" => Self::GameInitSupportMulti,
            "GAME_INIT_RECRUIT_SET" => Self::GameInitRecruitSet,
            "GAME_INIT_RECRUIT" => Self::GameInitRecruit,
            "GAME_INIT_EXPLORE_TOOL" => Self::GameInitExploreTool,
            "GAME_INIT_END" => Self::GameInitEnd,
            "RECRUIT" => Self::Recruit,
            "BATTLE" => Self::Battle,
            "BATTLE_REWARD" => Self::BattleReward,
            "SCENE" => Self::Scene,
            "SHOP" => Self::Shop,
            "GAME_SETTLE" => Self::GameSettle,
            "DICE" => Self::Dice,
            "SACRIFICE" => Self::Sacrifice,
            "EXPEDITION" => Self::Expedition,
            "BATTLE_SHOP" => Self::BattleShop,
            "PREDICT" => Self::Predict,
            "ALCHEMY" => Self::Alchemy,
            "ALCHEMY_REWARD" => Self::AlchemyReward,
            "CHANGE_COPPER" => Self::ChangeCopper,
            "DRAW_COPPER" => Self::DrawCopper,
            "USE_STASHED_TICKET" => Self::UseStashedTicket,
            "GILD_COPPER" => Self::GildCopper,
            _=>return None,
        })
    }
}

/// The index is a wire identity, not a position in the pending list. Preserve
/// accepted old indices verbatim when editing or consuming an existing event.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::rlv2) struct EventId(String);

impl EventId {
    pub(in crate::rlv2) fn read(event: &Value) -> RuleResult<Self> {
        event.field_str("index").filter(|s| !s.is_empty()).map(|s| Self(s.to_owned())).or_bad_request("事件编号缺失")
    }

    pub(in crate::rlv2) fn sequence(index: i64) -> Self { Self(format!("e_{index}")) }
    pub(in crate::rlv2) fn as_str(&self) -> &str { &self.0 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::rlv2) enum PlayerPhase<'a> {
    Inactive, Opening, Moving, Pending, Other(&'a str),
}

impl<'a> PlayerPhase<'a> {
    pub(in crate::rlv2) fn from_player(player: &'a Value) -> Self {
        match player.field_str("state").unwrap_or("") {
            "" | "NONE" => Self::Inactive,
            "INIT" => Self::Opening,
            "WAIT_MOVE" => Self::Moving,
            "PENDING" => Self::Pending,
            other => Self::Other(other),
        }
    }
}

/// The run lifecycle is derived. A pending list alone does not mean PENDING:
/// initial recruitment is still INIT, and a posted ending is never a new exploration.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::rlv2) enum Lifecycle { Absent, Preparing, Exploring, Settling }
impl Lifecycle {
    fn derive(phase: Option<&str>, events: &[Value])->Self{
        if events.iter().any(|e|EventKind::read(e)==Some(EventKind::GameSettle)){return Self::Settling}
        match phase{None|Some(""|"NONE")=>Self::Absent,Some("INIT")=>Self::Preparing,_=>Self::Exploring}
    }
    pub(in crate::rlv2) fn of(player:&Value)->Self{ Self::derive(player.field_str("state"),PendingQueue::view(player)) }
    pub(in crate::rlv2) fn stored(s:&mut PlayerState)->Self{
        if s.get_str(&["rlv2","current","game","theme"]).is_none_or(|v|v.is_empty()){ return Self::Absent; }
        let phase=s.get_str(&["rlv2","current","player","state"]);
        let events=s.get(&["rlv2","current","player","pending"]);
        Self::derive(phase.as_deref(),events.as_ref().and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]))
    }
    fn project(self, empty:bool)->&'static str{
        match self{Self::Preparing=>"INIT",Self::Settling=>"PENDING",Self::Absent=>"NONE", Self::Exploring if empty=>"WAIT_MOVE",Self::Exploring=>"PENDING"}
    }
}

#[derive(Default)]
pub(in crate::rlv2) struct PendingQueue(Vec<Value>);

impl PendingQueue {
    /// Read or edit just the pending slot for actions whose only other output is
    /// the player phase. No stale snapshot of property/cursor/trace is reinstalled.
    pub(in crate::rlv2) fn stored(state:&mut PlayerState)->RuleResult<Self>{
        let phase=state.get_str(&["rlv2","current","player","state"]);
        RuleError::reject_if(phase.as_deref().is_none_or(|p|p.is_empty()||p=="NONE"),"当前没有进行中的探索")?;
        let value=state.get(&["rlv2","current","player","pending"]);
        match value{Some(Value::Array(list))=>Ok(Self(list)),Some(Value::Null)|None=>Ok(Self::default()),_=>Err(RuleError::bad_request("单局事件队列格式错误"))}
    }

    pub(in crate::rlv2) fn commit_ready(self,s:&mut PlayerState)->RuleResult{
        let phase=Lifecycle::stored(s).project(self.is_empty());
        s.set_value(&["rlv2","current","player","pending"],Value::Array(self.0))?;
        s.set_value(&["rlv2","current","player","state"],json!(phase))?;Ok(())
    }

    /// Move the native list into the request, then install exactly that list.
    /// Preflight/lookup can borrow view() without copying or removing anything.
    pub(in crate::rlv2) fn take(player:&mut Value)->Self{
        Self(player.get_mut("pending").and_then(Value::as_array_mut).map(std::mem::take).unwrap_or_default())
    }

    pub(in crate::rlv2) fn from_player(player: &Value) -> Self {
        Self(Self::view(player).to_vec())
    }

    pub(in crate::rlv2) fn view(player: &Value) -> &[Value] {
        player.field_array("pending").map_or(&[], Vec::as_slice)
    }

    pub(in crate::rlv2) fn as_slice(&self) -> &[Value] {
        &self.0
    }

    pub(in crate::rlv2) fn front(&self) -> Option<&Value> {
        self.0.first()
    }

    pub(in crate::rlv2) fn is_empty(&self) -> bool {
        self.as_slice().is_empty()
    }

    pub(in crate::rlv2) fn find_kind(&self, kind: EventKind) -> Option<(usize, &Value)> {
        self.0.iter().enumerate().find(|(_, event)| {
            EventKind::read(event) == Some(kind)
        })
    }

    pub(in crate::rlv2) fn position(&self, index: &str) -> Option<usize> {
        self.0.iter().position(|event| event.field_str("index") == Some(index))
    }

    pub(in crate::rlv2) fn event_mut(&mut self, index: &str) -> Option<&mut Value> {
        let position = self.position(index)?;
        self.0.get_mut(position)
    }

    /// Updating a posted event may edit its content, never its identity or place.
    pub(in crate::rlv2) fn update(&mut self, id: &EventId, change: impl FnOnce(&mut Value)) -> bool {
        let Some(content) = self.event_mut(id.as_str()).and_then(|event| event.get_mut("content")) else { return false };
        change(content);
        true
    }

    pub(in crate::rlv2) fn insert_before(&mut self, anchor: &EventId, events: impl IntoIterator<Item=Value>) -> bool {
        let Some(at) = self.position(anchor.as_str()) else { return false };
        self.0.splice(at..at, events);
        true
    }

    pub(in crate::rlv2) fn project_ready(self, player: &mut Value) {
        player["state"] = json!(Lifecycle::of(player).project(self.is_empty()));
        self.install(player);
    }

    pub(in crate::rlv2) fn replace(&mut self, index: &str, event: Value) -> bool {
        self.position(index).is_some_and(|position| self.replace_at(position, event))
    }

    pub(in crate::rlv2) fn replace_at(&mut self, position: usize, event: Value) -> bool {
        if let Some(slot) = self.0.get_mut(position) {
            *slot = event;
            true
        } else {
            false
        }
    }

    pub(in crate::rlv2) fn consume(&mut self, index: &str) -> Option<Value> {
        let position = self.position(index)?;
        Some(self.0.remove(position))
    }

    pub(in crate::rlv2) fn consume_kind(&mut self, index: &str, kind: EventKind) -> Option<Value> {
        let position = self.0.iter().position(|event| {
            event.field_str("index") == Some(index) && EventKind::read(event) == Some(kind)
        })?;
        Some(self.0.remove(position))
    }

    /// Replace the selected event in place, without moving events inserted by a reward.
    pub(in crate::rlv2) fn splice(&mut self, index: &str, events: impl IntoIterator<Item = Value>) -> bool {
        if let Some(position) = self.position(index) {
            self.0.splice(position..=position, events);
            true
        } else {
            false
        }
    }

    pub(in crate::rlv2) fn prepend(&mut self, event: Value) {
        self.insert(0, event);
    }

    pub(in crate::rlv2) fn insert(&mut self, position: usize, event: Value) {
        self.0.insert(position, event);
    }

    pub(in crate::rlv2) fn extend(&mut self, events: impl IntoIterator<Item = Value>) {
        self.0.extend(events);
    }

    /// For a legacy theme hook that edits the continuation by event index.
    pub(in crate::rlv2) fn events_mut(&mut self) -> &mut Vec<Value> {
        &mut self.0
    }

    pub(in crate::rlv2) fn install(self, player: &mut Value) {
        player["pending"] = Value::Array(self.0);
    }
}

/// Read typed data only for the interaction being handled; unrelated and newer
/// fields remain in the original wire object.
pub(in crate::rlv2) struct RewardSelection { anchor:Option<EventId>, position:usize, group:i64 }
impl RewardSelection {
    pub(in crate::rlv2) fn choose(event:&Value,position:usize,index:i64,sub:i64)->Option<(Self,Value)>{
        if EventKind::read(event)!=Some(EventKind::BattleReward){return None}
        let row=event.pointer("/content/battleReward/rewards")?.as_array()?.iter().find(|r|r.field_i64("index")==Some(index))?;
        if row.field_i64("done").unwrap_or(0)!=0{return None}
        let item=row.field_array("items")?.iter().find(|i|i.field_i64("sub")==Some(sub))?.clone();
        Some((Self{anchor:EventId::read(event).ok(),position,group:index},item))
    }
    pub(in crate::rlv2) fn claim(self,queue:&mut PendingQueue)->RuleResult{
        let event=match self.anchor{Some(id)=>queue.event_mut(id.as_str()),None=>queue.0.get_mut(self.position).filter(|e|e.field_str("index").is_none())};
        let row=event.filter(|e|EventKind::read(e)==Some(EventKind::BattleReward))
            .and_then(|e|e.pointer_mut("/content/battleReward/rewards")).and_then(Value::as_array_mut)
            .and_then(|r|r.iter_mut().find(|g|g.field_i64("index")==Some(self.group)&&g.field_i64("done").unwrap_or(0)==0))
            .or_bad_request("选中的战斗奖励已不再可领取")?;
        row["done"]=json!(1);Ok(())
    }
}

pub(in crate::rlv2) fn started_battle<'a>(events:&'a [Value],expected:Option<&str>)->Option<(usize,&'a Value)>{
    events.iter().enumerate().find(|(_,e)| EventKind::read(e)==Some(EventKind::Battle)
        && e.pointer("/content/battle/state").and_then(Value::as_i64)==Some(1)
        && expected.is_none_or(|id|e.field_str("index")==Some(id)))
}

pub(in crate::rlv2) struct PendingScene<'a> {
    pub(in crate::rlv2) position: usize,
    pub(in crate::rlv2) event: &'a Value,
}

impl<'a> PendingScene<'a> {
    pub(in crate::rlv2) fn content(&self) -> RuleResult<&'a Value> {
        scene_content(self.event).or_bad_request("当前场景事件内容缺失")
    }
}

/// Opening support uses the same projected options under a different envelope.
pub(in crate::rlv2) fn scene_content(event: &Value) -> Option<&Value> {
    let content = event.get("content")?;
    if event.field_str("type") == Some("GAME_INIT_SUPPORT") {
        content.get("initSupport")?.get("scene")
    } else {
        content.get("scene")
    }
}

/// Scene-specific barriers. Only the prefix before the *first* scene is
/// relevant. The priority below is by kind, not by position in that prefix.
pub(in crate::rlv2) struct BarrierPolicy {
    gates: selection::SceneBarriers,
}

impl BarrierPolicy {
    pub(in crate::rlv2) fn for_theme(theme: &str) -> Self {
        Self { gates: selection::for_theme(theme).barriers }
    }

    pub(in crate::rlv2) fn first_scene<'p>(
        &self, current: &Value, player: &'p Value,
    ) -> RuleResult<PendingScene<'p>> {
        let pending = PendingQueue::view(player);
        let (position, event) = pending.iter().enumerate().find(|(_, event)| {
            matches!(EventKind::read(event), Some(EventKind::Scene | EventKind::GameInitSupport))
        }).or_bad_request("当前没有待处理的场景选项")?;
        self.check_prefix(current, &pending[..position])?;
        Ok(PendingScene { position, event })
    }

    fn check_prefix(&self, current: &Value, before: &[Value]) -> RuleResult<()> {
        if before.iter().any(|event| self.gates.is_stash_prompt(current, event)) {
            return Err(RuleError::bad_request("请先处理当前招募券"));
        }
        if self.gates.expedition && before.iter().any(|event| event["type"] == "EXPEDITION") {
            return Err(RuleError::bad_request("请先处理先行一步"));
        }
        if let Some(exchange) = self.gates.exchange {
            if before.iter().any(|event| exchange.blocks(event)) {
                return Err(RuleError::bad_request(exchange.message()));
            }
        }
        Ok(())
    }
}
