use crate::rlv2::{
    battle::policy::finish::{Rogue6, Rogue2, Rogue5, Legacy, Rogue1, Rogue3, Rogue4},
    common::{next_event_index, pending_event, run_counter_add, set_event_seq},
};
use dtnext_rules_core::prelude::*;
use crate::rlv2::{
    dice_event_content, economy::{ResourceQuote, SpendKind, locked_chest_quote}, pools::RunPoolConfig,
    rogue_1::endings, rogue_2::{combat, commission, modes}, rogue_3::{chaos, progress},
    rogue_4::{challenge, mechanics}, rogue_5::copper, rogue_6::{mechanics as grid, scrap},
    runtime::pending::PendingQueue,
};

pub(in crate::rlv2) struct ClaimPhase<'a, 'p> {
    pub state: &'a mut PlayerState,
    pub pkg: &'a crate::Context<'p>,
    pub player: &'a mut Value,
    pub current: &'a mut Value,
    pub theme: &'a str,
    pub detail: &'a Record<'a>,
    pub pool: Option<&'a RunPoolConfig>,
    pub now: i64,
    pub index: i64,
    pub sub: i64,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::rlv2) enum ClaimAction {
    #[default]
    Grant,
    Decline,
    Roll,
}

#[derive(Default)]
pub(in crate::rlv2) struct ClaimPlan {
    pub action: ClaimAction,
    tracked_before: Option<i64>,
}

pub(in crate::rlv2) trait ClaimRules: Sync {
    fn awards_recruit_tickets(&self) -> bool { true }
    fn filter_tickets(&self, _state: &mut PlayerState, _pool: &mut Vec<String>) -> RuleResult { Ok(()) }
    fn special_ticket(&self, _current: &Value) -> Option<&'static str> { None }
    fn ticket_override(&self, _pkg: &Package, _current: &Value, _ticket: &str, _source: &str) -> Option<String> { None }
    fn preflight(&self, _p: &mut ClaimPhase<'_, '_>, _item: &mut Value) -> RuleResult<ClaimPlan> { Ok(ClaimPlan::default()) }
    fn granted(&self, _p: &mut ClaimPhase<'_, '_>, _item: &Value, _plan: ClaimPlan) -> RuleResult { Ok(()) }
    fn close_markers(&self, _state: &mut PlayerState) -> RuleResult { Ok(()) }
    fn post_transition(&self, _state: &mut PlayerState, _pkg: &Package, _now: i64, _current: &mut Value, _player: &mut Value, _pushes: &mut Vec<Value>) -> RuleResult<bool> { Ok(false) }
    fn before_map_update(&self, _state: &mut PlayerState, _current: &Value) -> RuleResult { Ok(()) }
    fn persist_changed_parts(&self) -> &'static [&'static str] { &[] }
    fn persists_module_with_map(&self) -> bool { false }
}

impl ClaimRules for Legacy {}
impl ClaimRules for Rogue3 {}
impl ClaimRules for Rogue1 {
    fn preflight(&self, p: &mut ClaimPhase<'_, '_>, item: &mut Value) -> RuleResult<ClaimPlan> {
        if item["_actual_id"].as_str() == Some("1234") {
            let group = p.index.to_string();
            let path = ["rlv2", "run", "dramaRewards", &group];
            let actual = crate::ext::ext_get(p.state, &path).filter(Value::is_string).or_bad_request("当前剧目奖励已失效")?;
            item["_actual_id"] = actual;
            crate::ext::ext_remove(p.state, &path)?;
        }
        Ok(ClaimPlan::default())
    }
    fn granted(&self, p: &mut ClaimPhase<'_, '_>, _item: &Value, _plan: ClaimPlan) -> RuleResult {
        endings::update_route(p.current, p.player);
        Ok(())
    }
    fn close_markers(&self, state: &mut PlayerState) -> RuleResult {
        crate::ext::ext_remove(state, &["rlv2", "run", "dramaRewards"])?;
        Ok(())
    }
}

impl ClaimRules for Rogue2 {
    fn special_ticket(&self, current: &Value) -> Option<&'static str> {
        match modes::investigation(current) {
            Some(11) => Some("rogue_2_recruit_ticket_special"),
            Some(12) => Some("rogue_2_recruit_ticket_support"),
            _ => None,
        }
    }
    fn preflight(&self, p: &mut ClaimPhase<'_, '_>, item: &mut Value) -> RuleResult<ClaimPlan> {
        let tracked_before = commission::resource(p.player, p.current);
        let action = if item["id"].as_str() != Some("rogue_2_treasure") { ClaimAction::Grant }
            else {
                let (action, quote) = match combat::treasure_action(p.detail, p.sub)? {
                    combat::TreasureAction::Key =>
                        (ClaimAction::Grant, Some(locked_chest_quote(p.detail, p.theme)?)),
                    combat::TreasureAction::Dice { cost, .. } =>
                        (ClaimAction::Roll, Some(ResourceQuote::single(SpendKind::Reroll, cost)?)),
                    combat::TreasureAction::Break => (ClaimAction::Decline, None),
                };
                if let Some(quote) = quote {
                    item["_actual_id"].as_str().filter(|id| !id.is_empty()).or_bad_request("当前漂流秘匣没有已生成的奖励")?;
                    RuleError::reject_if(!quote.can_pay_parts(p.player, p.current), "开启漂流秘匣所需资源不足")?;
                    // The item grant charges the authored key once. The alternate
                    // route consumes its dice now and grants only through its continuation.
                    if action == ClaimAction::Roll { quote.pay_parts(p.player, p.current)?; }
                }
                action
            };
        Ok(ClaimPlan { action, tracked_before })
    }
    fn granted(&self, p: &mut ClaimPhase<'_, '_>, item: &Value, plan: ClaimPlan) -> RuleResult {
        if plan.action == ClaimAction::Roll {
            let combat::TreasureAction::Dice { cost, .. } = combat::treasure_action(p.detail, p.sub)? else {
                return Err(RuleError::bad_request("漂流秘匣未选择掷骰"));
            };
            if crate::rlv2::monthly::mode_tracks_objectives(p.pkg, &p.current["game"]) {
                crate::rlv2::monthly::note_item_use(p.state, "DICE_POINT", cost);
            }
            modes::progress(p.pkg, p.current, p.player, "ITEM_COST", "DICE_POINT", cost);
            combat::on_spend_dice(p.pkg, p.current, cost);
            let seq = next_event_index(p.state)?;
            let content = dice_event_content(p.pkg, p.theme, p.now, seq, p.current, p.detail,
                "rogue_2_dicegroup_9", false, 0, Vec::new(), p.pool);
            crate::ext::ext_set(p.state, &["rlv2", "run", "treasure", &format!("e_{seq}")], item["_actual_id"].clone())?;
            let mut pending = PendingQueue::from_player(p.player);
            let insert_at = pending.find_kind("BATTLE_REWARD").map_or(0, |(position, _)| position);
            pending.insert(insert_at, pending_event("DICE", seq, content));
            pending.install(p.player);
            p.player["state"] = json!("PENDING");
            set_event_seq(p.state, seq + 1)?;
        }
        commission::resources(p.player, p.current, plan.tracked_before);
        Ok(())
    }
}

impl ClaimRules for Rogue4 {
    fn filter_tickets(&self, state: &mut PlayerState, pool: &mut Vec<String>) -> RuleResult {
        let current = mechanics::current(state)?;
        challenge::filter_tickets(&current, pool);
        Ok(())
    }
    fn persist_changed_parts(&self) -> &'static [&'static str] { &["module", "inventory", "troop"] }
}

impl ClaimRules for Rogue5 {
    fn ticket_override(&self, pkg: &Package, current: &Value, ticket: &str, source: &str) -> Option<String> {
        copper::active_buffs(pkg, current).into_iter().find_map(|buff| {
            (buff.key == "change_reward" && buff.text("from").as_deref() == Some(ticket)
                && buff.text("mask").is_none_or(|mask| mask.split(',').any(|part| part.trim() == source)))
                .then(|| buff.text("to")).flatten()
        })
    }
    fn persist_changed_parts(&self) -> &'static [&'static str] { &["module", "inventory"] }
}

impl ClaimRules for Rogue6 {
    fn awards_recruit_tickets(&self) -> bool { false }
    fn post_transition(&self, state: &mut PlayerState, pkg: &Package, now: i64, current: &mut Value, player: &mut Value, pushes: &mut Vec<Value>) -> RuleResult<bool> {
        grid::after_action(state, pkg, now, current, player, pushes)
    }
    fn before_map_update(&self, state: &mut PlayerState, current: &Value) -> RuleResult { scrap::removal_delta(state, current) }
    fn persists_module_with_map(&self) -> bool { true }
}

pub(in crate::rlv2) fn gain_rogue_3_totem(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    id: &str,
    now: i64,
) -> RuleResult {
    let totem = some_or!(current.pointer("/module/totem").filter(|totem| totem.is_object()), return Ok(()));
    let mut pieces = totem["totemPiece"].as_array().cloned().unwrap_or_default();
    let index = pieces.iter()
        .filter_map(|piece| piece["index"].as_str()?.strip_prefix("t_")?.parse::<usize>().ok())
        .max().unwrap_or(pieces.len()).saturating_add(1);
    let index = format!("t_{index}");
    let mut piece = json!({"id": id, "index": index, "used": false, "ts": now});
    progress::mark_collected(state, pkg, "totem", id, now)?;
    if let Some(affix) = chaos::totem_affix(current, pkg, &index) {
        progress::mark_collected(state, pkg, "affix", &affix, now)?;
        piece["affix"] = json!(affix);
    }
    pieces.push(piece);
    current["module"]["totem"]["totemPiece"] = Value::Array(pieces);
    run_counter_add(state, &["samiTotem"], 1);
    Ok(())
}
