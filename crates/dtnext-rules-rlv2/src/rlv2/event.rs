use dtnext_rules_core::{ext, prelude::*};
macro_rules! event_kinds {
    ($($variant:ident => ($wire:literal,$field:literal)),+ $(,)?) => {
        #[derive(Debug,Clone,Copy,PartialEq,Eq)]
        pub(super) enum Kind { $($variant),+ }
        impl Kind {
            fn wire(self) -> &'static str { match self { $(Self::$variant => $wire),+ } }
            fn parse(tag:&str) -> Option<Self> { match tag { $($wire => Some(Self::$variant),)+ _ => None } }
            pub(super) fn payload(self) -> &'static str { match self { $(Self::$variant => $field),+ } }
        }
    };
}
event_kinds! {
GameInitModeRelic => ("GAME_INIT_MODE_RELIC","initModeRelic"),
GameInitRelic => ("GAME_INIT_RELIC","initRelic"),
GameInitGift => ("GAME_INIT_GIFT","initGift"),
GameInitRecruitSet => ("GAME_INIT_RECRUIT_SET","initRecruitSet"),
GameInitRecruit => ("GAME_INIT_RECRUIT","initRecruit"),
GameInitTeam => ("GAME_INIT_TEAM","initTeam"),
GameInitExploreTool => ("GAME_INIT_EXPLORE_TOOL","initExploreTool"),
GameInitSupport => ("GAME_INIT_SUPPORT","initSupport"),
GameInitSupportMulti => ("GAME_INIT_SUPPORT_MULTI","initSupportMulti"),
GameInitEnd => ("GAME_INIT_END","initEnd"),
Recruit => ("RECRUIT","recruit"),
Scene => ("SCENE","scene"),
Battle => ("BATTLE","battle"),
BattleReward => ("BATTLE_REWARD","battleReward"),
BattleShop => ("BATTLE_SHOP","battleShop"),
Dice => ("DICE","dice"),
Sacrifice => ("SACRIFICE","sacrifice"),
Expedition => ("EXPEDITION","expedition"),
Predict => ("PREDICT","predict"),
Alchemy => ("ALCHEMY","alchemy"),
AlchemyReward => ("ALCHEMY_REWARD","alchemyReward"),
ChangeCopper => ("CHANGE_COPPER","changeCopper"),
DrawCopper => ("DRAW_COPPER","drawCopper"),
GildCopper => ("GILD_COPPER","gildCopper"),
UseStashedTicket => ("USE_STASHED_TICKET","useStashedTicket"),
GameSettle => ("GAME_SETTLE","result"),
}
const PENDING: &[&str] = &["rlv2", "current", "player", "pending"];
const STATE: &[&str] = &["rlv2", "current", "player", "state"];
const SEQ: &[&str] = &["rlv2", "run", "nextEvent"];

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Phase {
    NoRun,
    Init,
    Explore,
    Settle,
}

pub(super) fn phase(s: &mut PlayerState) -> RuleResult<Phase> {
    if s.get_str(&["rlv2", "current", "game", "theme"]).is_none() {
        return Ok(Phase::NoRun);
    }
    if s.get(PENDING)
        .is_some_and(|q| q.array_items().any(|e| e["type"] == "GAME_SETTLE"))
    {
        return Ok(Phase::Settle);
    }
    match s.get_str(STATE).as_deref() {
        Some("INIT") => Ok(Phase::Init),
        Some("PENDING" | "WAIT_MOVE") => Ok(Phase::Explore),
        _ => Err(RuleError::internal("当前探索阶段无效")),
    }
}
fn pending(s: &mut PlayerState) -> RuleResult<Vec<Value>> {
    match s.get(PENDING) {
        Some(Value::Array(events)) => Ok(events),
        _ => Err(RuleError::internal("当前探索缺少 pending")),
    }
}
fn publish(s: &mut PlayerState, events: Vec<Value>, opening: bool) -> RuleResult {
    let mode = if opening {
        "INIT"
    } else if events.is_empty() {
        "WAIT_MOVE"
    } else {
        "PENDING"
    };
    s.set_value(PENDING, Value::Array(events))?;
    s.set_value(STATE, json!(mode))?;
    Ok(())
}
pub(super) fn first_id(s: &mut PlayerState) -> Option<String> {
    s.get(PENDING)?
        .get(0)?
        .field_str("index")
        .map(str::to_owned)
}
pub(super) fn first_kind(s: &mut PlayerState) -> Option<Kind> {
    Kind::parse(s.get(PENDING)?.get(0)?.field_str("type")?)
}
pub(super) fn front(s: &mut PlayerState, kind: Kind) -> RuleResult<(String, Value)> {
    let current = pending(s)?
        .into_iter()
        .next()
        .filter(|e| e["type"] == kind.wire())
        .ok_or_else(|| RuleError::bad_request(format!("当前待办不是 {kind:?}")))?;
    let id = current
        .field_str("index")
        .or_internal("事件编号缺失")?
        .to_owned();
    Ok((id, current["content"].clone()))
}
fn position(events: &[Value], id: &str) -> RuleResult<usize> {
    events
        .iter()
        .position(|r| r["index"] == id)
        .or_bad_request("待办不存在或已经结束")
}
pub(super) fn content(s: &mut PlayerState, id: &str) -> RuleResult<Value> {
    let events = pending(s)?;
    Ok(events[position(&events, id)?]["content"].clone())
}
pub(super) fn update(s: &mut PlayerState, id: &str, content: Value) -> RuleResult {
    let mut q = pending(s)?;
    let i = position(&q, id)?;
    q[i]["content"] = content;
    s.set_value(PENDING, Value::Array(q))?;
    Ok(())
}
pub(super) fn consume(s: &mut PlayerState, id: &str) -> RuleResult {
    let mut q = pending(s)?;
    let i = position(&q, id)?;
    q.remove(i);
    let opening = s.get_str(STATE).as_deref() == Some("INIT");
    publish(s, q, opening)
}
fn allocate(s: &mut PlayerState) -> RuleResult<String> {
    let seq = ext::ext_get_i64(s, SEQ).or_internal("缺少单局事件序号")?;
    ext::ext_set_i64(s, SEQ, seq.checked_add(1).or_internal("事件序号耗尽")?)?;
    Ok(format!("e_{seq}"))
}
pub(super) fn insert(
    s: &mut PlayerState,
    before: Option<&str>,
    kind: Kind,
    content: Value,
) -> RuleResult<String> {
    let mut q = pending(s)?;
    RuleError::internal_if(
        !content.is_object()
            || (kind != Kind::GameInitEnd && content.get(kind.payload()).is_none()),
        "待办类型与内容不匹配",
    )?;
    let pos = before
        .map(|id| position(&q, id))
        .transpose()?
        .unwrap_or(q.len());
    let id = allocate(s)?;
    q.insert(
        pos,
        json!({"index":id,"type":kind.wire(),"content":content}),
    );
    let opening = s.get_str(STATE).as_deref() == Some("INIT");
    publish(s, q, opening)?;
    Ok(id)
}
pub(super) fn begin_exploration(s: &mut PlayerState) -> RuleResult {
    let q = pending(s)?;
    RuleError::reject_if(!q.is_empty(), "开局选择尚未完成")?;
    publish(s, q, false)
}
pub(super) fn settle(s: &mut PlayerState, content: Value) -> RuleResult {
    let id = allocate(s)?;
    publish(
        s,
        vec![json!({"index":id,"type":"GAME_SETTLE","content":content})],
        false,
    )
}
