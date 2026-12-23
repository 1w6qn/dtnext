use super::{
    event, lifecycle, map, random, resource,
    runtime::{self, ActionContext, Theme},
};
use dtnext_rules_core::{ext, prelude::*};
mod menu;
pub(super) mod mission;
pub use mission::{node_mission, NodeMissionAction};

#[derive(Clone, Copy)]
enum Action {
    Display(i64),
    Pool(&'static str),
    Mission(i64),
    Dispatch,
    Sacrifice(&'static str),
    Portal(&'static str),
    Advance,
}

pub struct SelectChoiceOutcome {
    pub items: Vec<Value>,
    pub push_messages: Vec<Value>,
}
pub(super) fn open(s: &mut PlayerState, p: &Package, now: i64, kind: i64) -> RuleResult {
    if kind == 131072 && runtime::theme(s)? == "rogue_4" {
        event::insert(
            s,
            None,
            event::Kind::Alchemy,
            json!({"alchemy":{"isEnd":0,"canAlchemy":true}}),
        )?;
        return Ok(());
    }
    let mut ctx = ActionContext::new(s, p, now)?;
    let (content, actions) = menu::build(&mut ctx, kind)?;
    let id = event::insert(s, None, event::Kind::Scene, content)?;
    ext::ext_set(s, &["rlv2", "run", "scenes", &id], Value::Object(actions))?;
    Ok(())
}
fn ending(scene: &str) -> Value {
    json!({"scene":{"id":scene,"choices":{"choice_leave":1},"choiceAdditional":{"choice_leave":{"rewards":[]}},"independent":false}})
}
fn close(s: &mut PlayerState, id: &str) -> RuleResult {
    event::consume(s, id)?;
    ext::ext_remove(s, &["rlv2", "run", "scenes", id])?;
    Ok(())
}
pub(super) fn finish(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    id: &str,
    content: &Value,
) -> RuleResult<Vec<Value>> {
    RuleError::reject_if(
        content["scene"]["choices"]["choice_leave"] != 1,
        "场景尚有选择",
    )?;
    close(s, id)?;
    lifecycle::finish_visit(s, p, now)
}
pub fn select_choice(
    s: &mut PlayerState,
    p: &crate::Context<'_>,
    now: i64,
    choice: &str,
) -> RuleResult<SelectChoiceOutcome> {
    let (id, data) = event::front(s, event::Kind::Scene)?;
    let scene = &data["scene"];
    let state = &scene["choices"][choice];
    RuleError::reject_if(state != 1 && state != true, "当前场景未开放此选项")?;
    let mut reply = SelectChoiceOutcome {
        items: Vec::new(),
        push_messages: Vec::new(),
    };
    if choice == "choice_leave" {
        close(s, &id)?;
        reply.push_messages = lifecycle::finish_visit(s, p, now)?;
        return Ok(reply);
    }
    if scene["id"]
        .str_or_empty()
        .starts_with("scene_ro2_taskreward")
    {
        close(s, &id)?;
        mission::reward(s, p, now, choice, &mut reply.push_messages)?;
        return Ok(reply);
    }
    let plan = ext::ext_get(s, &["rlv2", "run", "scenes", &id, choice])
        .or_internal("场景缺少已发布的结果")?;
    if let Some(price) = plan.get("price") {
        resource::pay(
            s,
            p,
            price["id"].str_or_empty(),
            price["count"].i64_or_zero(),
        )?;
    }
    if plan["dispatch"] == true {
        event::insert(
            s,
            Some(&id),
            event::Kind::Expedition,
            json!({"expedition":{"_originEventIndex":id,"_choiceId":choice}}),
        )?;
        return Ok(reply);
    }
    close(s, &id)?;
    if let Some(ty) = plan.field_str("sacrifice") {
        event::insert(
            s,
            None,
            event::Kind::Sacrifice,
            json!({"sacrifice":{"type":ty,"_choiceId":choice,"priceId":null,"cost":0}}),
        )?;
        return Ok(reply);
    }
    if let Some(task) = plan.field_str("mission") {
        mission::accept(s, p, task)?;
    }
    if let Some(item) = plan.get("item") {
        resource::grant(
            s,
            p,
            now,
            item["id"].str_or_empty(),
            item["count"].i64_or_zero(),
            "choice",
            &mut reply.push_messages,
        )?;
        reply.items.push(item.clone());
    }
    if let Some(zone) = plan.field_str("portal") {
        map::enter_special(s, p, now, zone)?;
    } else if let Some(next) = plan.field_str("next") {
        event::insert(s, None, event::Kind::Scene, ending(next))?;
    } else if event::first_id(s).is_none() {
        reply
            .push_messages
            .extend(lifecycle::finish_visit(s, p, now)?);
    } else {
        event::insert(
            s,
            None,
            event::Kind::Scene,
            ending(scene["id"].str_or_empty()),
        )?;
    }
    Ok(reply)
}
pub fn expedition_choice(
    s: &mut PlayerState,
    _p: &Package,
    _now: i64,
    choice: Option<&str>,
    leave: bool,
) -> RuleResult<Vec<Value>> {
    let (child, content) = event::front(s, event::Kind::Expedition)?;
    let dispatch = &content["expedition"];
    let origin = dispatch
        .field_str("_originEventIndex")
        .or_internal("缺少派遣来源")?;
    let key = dispatch
        .field_str("_choiceId")
        .or_internal("缺少派遣选项")?;
    let parent = event::content(s, origin)?;
    RuleError::reject_if(parent["scene"]["choices"][key] != 1, "原派遣场景已改变")?;
    event::consume(s, &child)?;
    if !leave {
        let selected = choice.or_bad_request("尚未选择派遣干员")?;
        let path = ["rlv2", "current", "troop", "expedition"];
        let mut members = s
            .get(&path)
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        RuleError::reject_if(
            members.iter().any(|id| id == selected)
                || !s.contains(&["rlv2", "current", "troop", "chars", selected]),
            "队员不可派遣",
        )?;
        members.push(json!(selected));
        s.set_value(&path, json!(members))?;
        let next = ext::ext_get_str(s, &["rlv2", "run", "scenes", origin, key, "next"])
            .or_internal("派遣后续场景缺失")?;
        event::update(s, origin, ending(&next))?;
        ext::ext_remove(s, &["rlv2", "run", "scenes", origin])?;
    }
    Ok(vec![])
}
pub(super) fn return_expedition(s: &mut PlayerState) -> RuleResult {
    let path = ["rlv2", "current", "troop", "expedition"];
    let Some(ids) = s.get(&path).filter(|v| v.array_items().len() > 0) else {
        return Ok(());
    };
    let returned = ids
        .array_items()
        .filter_map(Value::as_str)
        .map(|id| json!({"instId":id}))
        .collect::<Vec<_>>();
    s.set_value(
        &["rlv2", "current", "troop", "expeditionReturn"],
        json!({"char":returned,"rewards":[]}),
    )?;
    s.set_value(
        &["rlv2", "current", "troop", "hasExpeditionReturn"],
        json!(true),
    )?;
    s.set_value(&path, json!([]))?;
    Ok(())
}
pub fn confirm_expedition_return(
    s: &mut PlayerState,
    _p: &crate::Context<'_>,
    _now: i64,
) -> RuleResult {
    let path = ["rlv2", "current", "troop", "hasExpeditionReturn"];
    RuleError::reject_if(s.get(&path) != Some(Value::Bool(true)), "没有归队通知")?;
    s.set_value(&path, json!(false))?;
    s.set_value(
        &["rlv2", "current", "troop", "expeditionReturn"],
        Value::Null,
    )?;
    Ok(())
}
