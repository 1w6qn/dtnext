use crate::rlv2::runtime::pending::EventKind;
use crate::rlv2::common::RunSection;
use dtnext_rules_core::prelude::*;
use super::economy::{ResourceQuote,SpendKind,policy};
use super::runtime::{Decision,RunTxn,pending::{EventId,PendingQueue}};
use super::random::{RunRandom,RngDomain};
use super::*;
use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_data::List;
use std::collections::{BTreeMap, BTreeSet};

mod ticket;
use ticket::{activation, stash};
use candidate::assist;
mod candidate;
pub(in crate::rlv2) mod effects;
mod initial;

use initial::{rogue_6_initial_ticket_ready, ROGUE_6_RANDOM_TICKET};
pub(super) use initial::{
    battle_recruit_ticket_pool, initial_tickets_processed, require_initial_tickets,
    profession_ticket, profession_tickets,
};
pub use initial::choose_initial_recruit_set;
use effects::{
    finish_ticket_recruit_effects, reserved_limited_direct_tickets, save_ticket_recruit_effects,
    unavailable_once_relics,
};
pub(super) use stash::{reward_stashed_recruit_on_floor, stashed_ticket_count};
pub use stash::{stash_recruit_ticket, use_stashed_ticket};
pub use assist::{get_ticket_assist_list, recruit_assist_char};
use candidate::{
    AMIYA, amiya_ticket_form, band_recruit_effect, base_hope, candidate_effects,
    difficulty_hope_delta, list_contains_i64, mark_candle_ticket,
    project_amiya_ticket_form, recruit_ticket_info, temporary_chance,
    temporary_pool, temporary_recruit_candidate, temporary_recruit_char,
    ticket_allows_rarity, ticket_definition, ticket_professions,
};
pub(super) use candidate::value_round_i64;
pub(super) use candidate::{
    owned_operator, upgrade_source,
};
pub(super) use super::troop::{build_recruit_candidate, project_capped_skills, project_direct_upgrade};
use super::troop::{CharacterOrigin, RecruitAction, deploy_from_quote};
pub use candidate::repair_recruit_skills;
pub use activation::active_recruit_ticket;
pub(super) use activation::activate_recruit_ticket_in_current;
pub use activation::repair_pending_reward_tickets;


#[derive(Clone,Copy,PartialEq,Eq)]
pub(in crate::rlv2) enum TicketEffect { Cure, Candle }

pub(in crate::rlv2) fn custom_ticket_effect(
    pkg: &Package, detail: &Record<'_>, id: &str,
) -> Option<TicketEffect> {
    let ticket = detail.dict_record("CustomTickets", id)?;
    if ticket.nonempty_str("Id") != Some(id)
        || roguelike_item_type(pkg, detail, id).as_deref() != Some("CUSTOM_TICKET")
    {
        return None;
    }
    match pkg.enum_name("enum__Torappu_CustomTicketType", ticket.i64_or_zero("SubType"))? {
        "PURIFY" => Some(TicketEffect::Cure),
        "GET_CANDLE" => Some(TicketEffect::Candle),
        _ => None,
    }
}

#[derive(Clone,Copy)]
struct SpecialTicket {
    effect:TicketEffect,
    candidates:fn(&Value)->Vec<Value>,
    prepare:fn(&mut PlayerState,&Value,&mut Value)->RuleResult<Option<String>>,
    add_pending:bool,
}
#[derive(Clone,Copy)]
enum RecruitCounter { NewOperator, BeyondOpening, None }
type BindRecruit=fn(&Package,&mut Value,&str,bool,&mut Value,&str,&mut Vec<Value>);
type TrackRoster=fn(&mut PlayerState,&Package,&Value,&mut Value,bool)->RuleResult;
type TrackOpening=fn(&mut PlayerState,&Package,&mut Value,&Value,i64,bool,bool,bool);

#[derive(Clone,Copy)]
pub(in crate::rlv2) struct RecruitRules {
    pub wait_for_initial_group:bool,
    allow_stash_assist:bool,
    record_professions:bool,
    monthly_troop:bool,
    forced_starting_ticket:Option<(&'static str,i64)>,
    qualified_temporary:Option<fn(&Value,bool,&str)->bool>,
    artifice_rarities:Option<fn(&Package,&Value)->BTreeSet<i64>>,
    operator_discount:Option<fn(&str,&Value)->i64>,
    challenge_upgrade_cost:Option<fn(&Value,bool)->i64>,
    refresh_progress:Option<fn(&mut PlayerState,&Package)->RuleResult>,
    special:Option<SpecialTicket>,
    counter:RecruitCounter,
    band_direct:bool,
    bind:Option<BindRecruit>,
    recruited:Option<fn(&Package,&Value,&mut Value,&Value)>,
    roster:Option<TrackRoster>,
    opening:Option<TrackOpening>,
    troop_refresh:Option<fn(&mut PlayerState,&Package)->RuleResult>,
}

impl RecruitRules {
    fn special_ticket(self, pkg: &Package, detail: &Record<'_>, id: Option<&str>) -> Option<SpecialTicket> {
        let effect = custom_ticket_effect(pkg, detail, id?)?;
        self.special.filter(|ticket| ticket.effect == effect)
    }

    fn record_profession(self, state: &mut PlayerState, pkg: &Package, result: &Value) {
        if !self.record_professions {
            return;
        }
        let profession = result.field_str("currentTmpl")
            .and_then(|id| dtnext_rules_core::character::char_profession(pkg, id))
            .or_else(|| dtnext_rules_core::character::char_profession(pkg, result["charId"].as_str()?));
        if let Some(profession) = profession {
            run_counter_add(state, &["recruitedProfessions", &profession], 1);
        }
    }

    fn count(self,state:&mut PlayerState,ticket:&Value,upgrade:bool,cure:bool) {
        let track=match self.counter {
            RecruitCounter::NewOperator=>!upgrade && !cure,
            RecruitCounter::BeyondOpening=>ticket["from"]!="initial",
            RecruitCounter::None=>false,
        };
        if track {run_counter_add(state,&["recruits"],1);}
    }
}

fn prepare_cure(_state:&mut PlayerState,current:&Value,candidate:&mut Value)->RuleResult<Option<String>> {
    let inst=candidate["troopInstId"].str_or_empty().to_owned();
    let Some(operator)=current["troop"]["chars"].get(&inst).filter(|op|op["charId"]==candidate["charId"]) else {
        return Ok(None);
    };
    let mut after=operator.clone();
    if !super::rogue_2_combat::purify(&mut after) {return Ok(None);}
    after["isCure"]=json!(true);
    after["isUpgrade"]=json!(false);
    after["population"]=json!(0);
    after["troopInstId"]=json!(inst);
    *candidate=after;
    Ok(Some(inst))
}

fn prepare_candle(state:&mut PlayerState,current:&Value,candidate:&mut Value)->RuleResult<Option<String>> {
    let inst=candidate["troopInstId"].str_or_empty().to_owned();
    let Some(ch)=current["troop"]["chars"].get(&inst)
        .filter(|ch|ch["charId"]==candidate["charId"] && !super::rogue_5_mechanics::candled(ch)) else {
        return Ok(None);
    };
    *candidate=ch.clone();
    candidate["population"] = json!(0);
    candidate["isUpgrade"] = json!(false);
    candidate["troopInstId"] = json!(inst);
    super::rogue_5_mechanics::set_candle(candidate);
    super::rogue_5_mechanics::borrow_candle(state)?;
    run_counter_add(state,&["candledChars"],1);
    Ok(Some(inst))
}

fn record_commission_roster(state:&mut PlayerState,pkg:&Package,current:&Value,player:&mut Value,upgrade:bool)->RuleResult {
    super::rogue_2_commission::recruited(player,upgrade);
    if upgrade {run_counter_add(state,&["caerulaUpgrades"],1);}
    super::rogue_2_archive::record_roster(state,pkg,&current["troop"]["chars"])
}

const PLAIN_RECRUIT:RecruitRules=RecruitRules{
    wait_for_initial_group:false,allow_stash_assist:true,record_professions:false,monthly_troop:false,
    forced_starting_ticket:None,qualified_temporary:None,artifice_rarities:None,operator_discount:None,
    challenge_upgrade_cost:None,refresh_progress:None,special:None,counter:RecruitCounter::None,band_direct:false,
    bind:None,recruited:None,roster:None,opening:None,troop_refresh:None,
};
pub(in crate::rlv2) const RECRUIT_1:RecruitRules=RecruitRules{
    wait_for_initial_group:true,record_professions:true,opening:Some(super::rogue_1_opening::recruit),..PLAIN_RECRUIT
};
pub(in crate::rlv2) const RECRUIT_2:RecruitRules=RecruitRules{
    special:Some(SpecialTicket {
        effect:TicketEffect::Cure,candidates:super::rogue_2_combat::purify_candidates,
        prepare:prepare_cure,add_pending:true,
    }),
    counter:RecruitCounter::NewOperator,monthly_troop:true,recruited:Some(super::rogue_2_modes::recruit),
    roster:Some(record_commission_roster),..PLAIN_RECRUIT
};
pub(in crate::rlv2) const RECRUIT_3:RecruitRules=RecruitRules {
    artifice_rarities:Some(super::rogue_3_totem::temporary_recruit_rarities),
    refresh_progress:Some(super::rogue_3_modes::refresh_investigation_tasks),..PLAIN_RECRUIT
};
pub(in crate::rlv2) const RECRUIT_4:RecruitRules=RecruitRules{
    troop_refresh:Some(super::rogue_4_mechanics::refresh_troop),
    qualified_temporary:Some(super::rogue_4_challenge::guaranteed_temporary),
    operator_discount:Some(super::rogue_4_mechanics::tinman_recruit_hope_delta),
    challenge_upgrade_cost:Some(super::rogue_4_challenge::upgrade_hope),..PLAIN_RECRUIT
};
pub(in crate::rlv2) const RECRUIT_5:RecruitRules=RecruitRules{
    allow_stash_assist:false,special:Some(SpecialTicket{
        effect:TicketEffect::Candle,
        candidates:super::rogue_5_mechanics::candle_candidates,prepare:prepare_candle,add_pending:false,
    }),..PLAIN_RECRUIT
};
pub(in crate::rlv2) const RECRUIT_6:RecruitRules=RecruitRules{
    wait_for_initial_group:true,counter:RecruitCounter::BeyondOpening,band_direct:true,
    forced_starting_ticket:Some((ROGUE_6_RANDOM_TICKET,4)),
    bind:Some(|pkg,current,id,upgrade,result,inst,pushes|{
        super::rogue_6_relics::bind_recruit(pkg,current,id,upgrade,result,inst,pushes);
    }),..PLAIN_RECRUIT
};

pub(super) const RETIRED_TROOP_INST: &[&str] = &["rlv2", "run", "retiredTroopInst"];

pub(super) fn next_troop_inst(state: &mut PlayerState, chars: &Map<String, Value>) -> RuleResult<i64> {
    let retired = crate::ext::ext_get(state, RETIRED_TROOP_INST)
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
    chars
        .keys()
        .filter_map(|key| key.parse::<i64>().ok())
        .fold(retired, i64::max).checked_add(1).or_internal("对局干员实例编号已耗尽")
}

pub(super) fn pending_ticket_index(event: &Value) -> Option<&str> {
    if event["type"] != "RECRUIT" {
        return None;
    }
    event.pointer("/content/recruit/ticket")?.as_str()
}

fn has_recruit_pending(player: &Value, ticket_index: &str) -> bool {
    common::pending_slice(player)
        .iter()
        .any(|event| pending_ticket_index(event) == Some(ticket_index))
}

fn remove_recruit_pending(player: &mut Value, id: &str) -> bool {
    let Some(event)=PendingQueue::view(player).iter().find(|event|pending_ticket_index(event)==Some(id)) else {return false};
    let Ok(identity)=EventId::read(event) else {return false};
    let mut queue=PendingQueue::take(player);
    let removed=queue.consume_kind(identity.as_str(),EventKind::Recruit).is_some();
    if !removed {queue.install(player);return false}
    queue.project_ready(player);
    true
}

fn ensure_recruit_pending(
    state: &mut PlayerState,
    player: &mut Value,
    ticket_index: &str,
) -> RuleResult<bool> {
    if has_recruit_pending(player, ticket_index) {
        return Ok(false);
    }
    let event_index = next_event_index(state)?;
    let mut pending=PendingQueue::take(player);
    pending.prepend(
        json!({
            "index": format!("e_{event_index}"),
            "type": "RECRUIT",
            "content": { "recruit": { "ticket": ticket_index } },
        }),
    );
    pending.install(player);
    Ok(true)
}

fn change_ticket(
    state: &mut PlayerState,
    update: impl FnOnce(&mut PlayerState, &mut Value) -> RuleResult<bool>,
) -> RuleResult<bool> {
    RunTxn::decide(state,|candidate|{
        let mut current=common::require_current(candidate)?;
        let changed=update(candidate,&mut current)?;
        Ok(if changed {Decision::Commit(true)} else {Decision::Unchanged(false)})
    })
}

fn ticket_theme(current: &Value) -> RuleResult<&str> {
    current["game"]["theme"].as_str().filter(|theme| !theme.is_empty())
        .or_bad_request("当前没有进行中的集成战略对局")
}

fn first_waiting_buff(current:&Value)->Option<String> {
    current["inventory"]["recruit"].object_entries().filter_map(|(id,t)|{
        (t["from"]=="buff" && t["state"]==0).then_some(())?;
        Some((id.strip_prefix("t_")?.parse::<u64>().ok()?,id.to_owned()))
    }).min_by_key(|(n,_)|*n).map(|(_,id)|id)
}

/// The next child does not exist on the wire until the previous selection
/// finishes; its candidates must use the newly committed troop, not the old one.
fn publish_waiting_buff(state:&mut PlayerState,pkg:&Package,current:&mut Value)->RuleResult<bool>{
    if common::pending_slice(&current["player"]).iter().any(|e|pending_ticket_index(e).is_some()) {return Ok(false);}
    let Some(id)=first_waiting_buff(current) else {return Ok(false);};
    let ts=current["inventory"]["recruit"][&id]["ts"].i64_or_zero();
    let opened=activate_recruit_ticket_in_current(state,pkg,ts,&id,current)?;
    RuleError::internal_if(!opened,"连续招募券无法生成候选")?;
    Ok(true)
}

fn retire_ticket(state: &mut PlayerState, pkg:&Package, current: &mut Value, id: &str) -> RuleResult {
    let ticket = &mut current["inventory"]["recruit"][id];
    close_ticket(ticket, None);
    finish_ticket_recruit_effects(state, id, None, false)?;
    let removed=remove_recruit_pending(&mut current["player"],id);
    let opened=publish_waiting_buff(state,pkg,current)?;
    state.save_part(RunSection::Inventory,&current["inventory"])?;
    if removed || opened {state.save_part(RunSection::Player,&current["player"])?;}
    Ok(())
}

fn close_ticket(ticket: &mut Value, result: Option<&Value>) {
    ticket["state"] = json!(2);
    ticket["list"] = json!([]);
    ticket["result"] = result.cloned().unwrap_or(Value::Null);
    if let Some(map) = ticket.as_object_mut() {
        for field in ["assistList", "starFriendAssistList"] {
            if map.contains_key(field) { map.insert(field.into(), json!({})); }
        }
    }
}

pub(super) enum TicketSource {
    Buff,
    Shop,
    Battle,
    Stash,
}

pub(super) fn add_recruit_ticket_entry(
    current: &mut Value,
    ticket_id: &str,
    now: i64,
    source: TicketSource,
) -> RuleResult<String> {
    let (from, need_assist) = match source {
        TicketSource::Buff => ("buff", false),
        TicketSource::Shop => ("shop", false),
        TicketSource::Battle => ("battle", false),
        TicketSource::Stash => ("stash", policy::require(ticket_theme(current)?)?.recruit.allow_stash_assist),
    };
    let recruit = current.pointer_mut("/inventory/recruit")
        .and_then(Value::as_object_mut).or_internal("对局招募券库存缺失或无效")?;
    let index = next_slot_index(recruit.keys(), "t_", 1);
    recruit.insert(
        index.clone(),
        json!({
            "index": index,
            "id": ticket_id,
            "state": 0,
            "list": [],
            "result": null,
            "ts": now,
            "from": from,
            "mustExtra": 0,
            "needAssist": need_assist,
        }),
    );
    Ok(index)
}

pub(super) fn gain_ticket_from(
    state: &mut PlayerState, pkg: &Package, player: &mut Value, current: &mut Value,
    ticket_id: &str, now: i64, source: TicketSource,
) -> RuleResult {
    let queued = matches!(source, TicketSource::Buff);
    let index = add_recruit_ticket_entry(current, ticket_id, now, source)?;
    current["player"] = player.clone();
    if queued {
        publish_waiting_buff(state,pkg,current)?;
        *player=current["player"].clone();
        return Ok(());
    }
    ensure_recruit_pending(state, &mut current["player"], &index)?;
    RuleError::internal_if(!activate_recruit_ticket_in_current(state, pkg, now, &index, current)?, "奖励招募券缺少候选配置")?;
    *player = current["player"].clone();
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecruitOutcome {
    /// recruitChar 成功时返回的 chars（官方是完整养成结构的单元素数组）。
    pub chars: Vec<Value>,
    pub pushes: Vec<Value>,
    pub changed: bool,
}

fn record_recruit(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    ticket: &Value,
    result: &Value,
    cost: i64,
) -> RuleResult {
    super::settle::record_recruit(state, pkg, current, ticket, result, cost)?;
    let upgrade = result["isUpgrade"] == true;
    if upgrade {
        run_counter_add(state, &["upgradeChar"], 1);
    }
    if matches!(current["game"]["theme"].as_str(), Some("rogue_4" | "rogue_5" | "rogue_6")) {
        run_counter_add(state, &["hopeSpent"], cost);
        if !upgrade {
            run_counter_add(state, &["hiredChars"], 1);
            if result["type"] == "ASSIST" {
                run_counter_add(state, &["assistRecruits"], 1);
            }
            if matches!(result["type"].as_str(), Some("FREE" | "THIRD")) || ticket["id"].as_str().is_some_and(|id| id.contains("_temp_")) {
                run_counter_add(state, &["tempRecruits"], 1);
            }
        }
    }
    Ok(())
}

fn select_published_option(ticket:&Value, option_id:&str)->RuleResult<Option<Value>> {
    let mut options=ticket["list"].array_items().filter(|v|v["instId"].as_str()==Some(option_id));
    let candidate=options.next().cloned();
    RuleError::reject_if(options.next().is_some(),"招募券包含重复候选编号")?;
    Ok(candidate)
}

#[derive(Clone, Copy)]
struct HopeQuote(i64);

struct HopeTerms<'a> {
    theme: &'a str,
    rarity: i64,
    source: &'a Value,
    promote: bool,
    waive_base: bool,
    initial: bool,
    use_operator_discount: bool,
    effect_delta: i64,
    stash_discount: i64,
}

impl HopeQuote {
    fn for_option(state: &mut PlayerState, pkg: &Package, current: &Value, terms: HopeTerms<'_>) -> RuleResult<Self> {
        let rules = policy::require(terms.theme)?.recruit;
        let char_id = terms.source["charId"].as_str().or_internal("招募希望报价缺少干员定义")?;
        let base = if terms.waive_base { 0 } else { base_hope(terms.theme, terms.rarity, terms.promote) };
        let modifier = if terms.promote {
            rules.challenge_upgrade_cost.map_or(0, |f| f(current,true))
        } else {
            let operator = if terms.use_operator_discount { rules.operator_discount.map_or(0, |f| f(terms.theme,terms.source)) } else { 0 };
            operator.saturating_add(difficulty_hope_delta(pkg,current,terms.rarity,terms.initial))
        };
        let price = crate::rlv2::training_effects::hope_cost(state,pkg,terms.theme,char_id,
            base.saturating_add(modifier).saturating_add(terms.effect_delta),terms.promote);
        Ok(Self(price.saturating_sub(terms.stash_discount).max(0)))
    }

    fn published(candidate: &Value) -> RuleResult<Self> {
        candidate["population"].as_i64().filter(|n| *n >= 0).map(Self)
            .or_bad_request("该候选没有已发布的有效希望报价；未招募")
    }
}

struct RecruitEntry {
    player: Value,
    cost: i64,
    troop: Value,
    troop_chars: Map<String, Value>,
}

fn prepare_recruit(current: &mut Value, result: &Value) -> RuleResult<RecruitEntry> {
    let mut player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let cost = HopeQuote::published(result)?.0;
    let quote=ResourceQuote::single(SpendKind::Hope {reduce_max:false},cost)?;
    quote.pay_parts(&mut player,current)?;
    let mut troop = current.get("troop").cloned().unwrap_or_else(|| json!({}));
    let troop_chars = match troop.get_mut("chars").map(Value::take) {
        Some(Value::Object(chars)) => chars,
        _ => Map::new(),
    };
    Ok(RecruitEntry { player, cost, troop, troop_chars })
}

impl RecruitOutcome {
    fn empty() -> Self {
        Self::default()
    }
}

/// 官服 res1051 的响应保留候选序号，入队后才按编队顺序分配实例号。
fn refresh_recruit_progress(state:&mut PlayerState,pkg:&Package)->RuleResult {
    if let Some(update)=current_theme(state).as_deref().and_then(policy::of).and_then(|p|p.recruit.refresh_progress) {update(state,pkg)?;}
    Ok(())
}

pub fn recruit_char(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    ticket_index: &str,
    option_id: &str,
) -> RuleResult<RecruitOutcome> {
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).decide(|candidate, pkg, now|{
        let outcome=recruit_char_inner(candidate,pkg,now,ticket_index,option_id)?;
        if !outcome.changed { return Ok(Decision::Unchanged(outcome)); }
        refresh_recruit_progress(candidate,pkg)?;
        Ok(Decision::Commit(outcome))
    })
}

fn recruit_char_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    ticket_index: &str,
    option_id: &str,
) -> RuleResult<RecruitOutcome> {
    RuleError::reject_if(current_theme(state).is_none(), "当前没有进行中的集成战略对局")?;
    let mut current = common::require_current(state)?;
    let mut inventory = some_or!(current.get("inventory").cloned(), return Ok(RecruitOutcome::empty()));
    let mut recruit = some_or!(inventory.field_object("recruit").cloned(), return Ok(RecruitOutcome::empty()));
    let mut ticket = some_or!(recruit.get(ticket_index).cloned(), return Ok(RecruitOutcome::empty()));
    let ticket_state = ticket.field_i64("state").unwrap_or(0);
    if ticket_state == 2 {
        let result = ticket.get("result").cloned().unwrap_or(Value::Null);
        if result.is_null() {
            return Ok(RecruitOutcome::empty());
        }
        return Ok(RecruitOutcome {
            chars: vec![result],
            ..Default::default()
        });
    }
    if ticket_state != 1 {
        return Ok(RecruitOutcome::empty());
    }
    let rules=policy::require(ticket_theme(&current)?)?.recruit;
    if rules.wait_for_initial_group
        && ticket["from"].as_str() == Some("initial")
        && !rogue_6_initial_ticket_ready(&current, ticket_index)
    {
        return Ok(RecruitOutcome::empty());
    }
    let Some(mut result)=select_published_option(&ticket,option_id)? else {return Ok(RecruitOutcome::empty());};
    let detail = common::theme_detail(pkg, ticket_theme(&current)?)?;
    let special = rules.special_ticket(pkg, &detail, ticket["id"].as_str());
    let action = match special.map(|ticket| ticket.effect) {
        Some(TicketEffect::Cure) => RecruitAction::Cure,
        Some(TicketEffect::Candle) => RecruitAction::Candle,
        None if result["isUpgrade"] == true => RecruitAction::Promote,
        None => RecruitAction::Hire,
    };
    let candle_only = matches!(action, RecruitAction::Candle);
    let cure_only = matches!(action, RecruitAction::Cure);
    let custom_only = action.special();
    let upgrade = action.promotes();
    let existing=if let Some(special)=special {
        let Some(inst)=(special.prepare)(state,&current,&mut result)? else {return Ok(RecruitOutcome::empty())};
        Some(inst)
    } else if upgrade {
        let inst = result["troopInstId"].str_or_empty()
            .to_owned();
        let Some(ch) = current["troop"]["chars"].get(&inst).filter(|ch| {
            ch["charId"] == result["charId"] && ch["upgradeLimited"].as_bool() == Some(true)
        }) else {
            return Ok(RecruitOutcome::empty());
        };
        let mut buffs = result["charBuff"].as_array().cloned().unwrap_or_default();
        for buff in ch["charBuff"].array_items() {
            if !buffs.contains(buff) {
                buffs.push(buff.clone());
            }
        }
        result["charBuff"] = json!(buffs);
        Some(inst)
    } else {
        // 只有券的 ExtraCharIds 生成 THIRD_LOW 预备干员，同名可多次入队。
        if result["type"] != "THIRD_LOW"
            && result["charId"].as_str().is_some_and(|id| super::mercenary::in_troop(&current, id, false))
        {
            return Ok(RecruitOutcome::empty());
        }
        None
    };
    // A legacy published band offer may predate the reservation ledger. Settle
    // its one actual acquisition, without recalculating or downgrading the quote.
    if rules.band_direct && action.hired() && result["type"]=="UPGRADE_BUFF"
        && !crate::ext::ext_get(state,&["rlv2","run","recruitEffects","limitedDirect",ticket_index])
            .is_some_and(|v|v.array_items().any(|o|o.as_str()==Some(option_id))) {
        let key=super::rogue_6_bands::DIRECT_RECRUITS_USED;
        let used=crate::ext::ext_get_i64(state,key).unwrap_or(0);
        crate::ext::ext_set_i64(state,key,used.saturating_add(1))?;
    }
    project_capped_skills(pkg, &mut result);
    result["instId"] = json!(option_id);
    let RecruitEntry { mut player, cost, mut troop, mut troop_chars } =
        prepare_recruit(&mut current, &result)?;
    let troop_no = match existing {
        Some(inst) => inst,
        None => next_troop_inst(state, &troop_chars)?.to_string(),
    };
    let mut pushes = Vec::new();
    if let Some(bind)=rules.bind {
        current["inventory"]=inventory;
        bind(
            pkg,
            &mut current,
            ticket["id"].str_or_empty(),
            upgrade,
            &mut result,
            &troop_no,
            &mut pushes,
        );
        inventory = current["inventory"].take();
    }
    let troop_char = deploy_from_quote(&result, &troop_no, troop_chars.get(&troop_no), action);
    troop_chars.insert(troop_no, troop_char);
    troop["chars"] = Value::Object(troop_chars);
    current["troop"] = troop;
    close_ticket(&mut ticket, Some(&result));
    if !custom_only {
        record_recruit(state, pkg, &current, &ticket, &result, cost)?;
    }
    if !custom_only { rules.count(state,&ticket,upgrade,false); }
    if !custom_only && !upgrade {
        rules.record_profession(state, pkg, &result);
    }
    recruit.insert(ticket_index.to_string(), ticket);
    inventory["recruit"] = Value::Object(recruit);
    current["inventory"] = inventory;
    let module_before = current["module"].clone();
    if let Some(track)=rules.recruited.filter(|_|!custom_only&&!upgrade) {track(pkg,&current,&mut player,&result);}
    if let Some(roster)=rules.roster.filter(|_|!cure_only) {roster(state,pkg,&current,&mut player,upgrade)?;}
    if !custom_only {
        super::training_effects::after_recruit(
            state,
            pkg,
            &mut current,
            &mut player,
            &result,
            now,
            &mut pushes,
        )?;
    }
    if let Some(opening)=rules.opening {
        opening(
            state, pkg, &mut player, &result, cost,
            upgrade, false, matches!(result["type"].as_str(), Some("FREE" | "THIRD" | "THIRD_LOW")),
        );
    }
    if current["module"] != module_before {
        state.save_part(RunSection::Module, &current["module"])?;
    }
    remove_recruit_pending(&mut player, ticket_index);
    current["player"] = player;
    finish_ticket_recruit_effects(state, ticket_index, Some(option_id), true)?;
    publish_waiting_buff(state,pkg,&mut current)?;
    let player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let inventory = current
        .get("inventory")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let troop = current.get("troop").cloned().unwrap_or_else(|| json!({}));
    state.save_part(RunSection::Player, player)?;
    state.save_part(RunSection::Inventory, inventory)?;
    state.save_part(RunSection::Troop, troop)?;
    if !custom_only && !upgrade {
        super::rogue_1::endings::note_archive_roster(state, pkg, &current["game"], &current["troop"]["chars"])?;
    }
    if let Some(refresh)=rules.troop_refresh {refresh(state,pkg)?;}
    if !custom_only && !upgrade {
        scrap::on_recruit(state)?;
        if let Some(id) = result["charId"].as_str() {
            super::collection::recruit(state, pkg, now, id)?;
        }
    }
    let candle = result["charBuff"].as_array().is_some_and(|buffs| {
        buffs
            .iter()
            .any(|buff| buff.as_str() == Some("rogue_5_candle_1"))
    });
    if candle_only {
        if current["game"]["mode"].as_str() == Some("NORMAL") {
            if let Some(id) = result["charId"].as_str() {
                super::training::candle_acquired(state, id)?;
            }
        }
    } else if !cure_only {
        super::training::recruit(state, &current, &result, candle)?;
    }
    Ok(RecruitOutcome {
        chars: vec![result],
        pushes,
        changed: true,
    })
}

/// 放弃招募时保留票据与已产生的招募结果。
pub fn close_recruit_ticket(state: &mut PlayerState, pkg:&Package, id: &str) -> RuleResult<bool> {
    change_ticket(state, |state, current| {
        let theme = ticket_theme(current)?;
        let ticket = some_or!(current["inventory"]["recruit"].get(id), return Ok(false));
        if matches!(ticket["state"].as_i64(), Some(2 | 3)) {
            if !remove_recruit_pending(&mut current["player"], id) {
                return Ok(false);
            }
            if publish_waiting_buff(state,pkg,current)? {state.save_part(RunSection::Inventory,&current["inventory"])?;}
            state.save_part(RunSection::Player, &current["player"])?;
            return Ok(true);
        }
        if policy::require(theme)?.recruit.wait_for_initial_group
            && ticket["from"] == "initial"
            && !rogue_6_initial_ticket_ready(current, id)
        {
            return Ok(false);
        }
        retire_ticket(state,pkg,current,id)?;
        Ok(true)
    })
}
