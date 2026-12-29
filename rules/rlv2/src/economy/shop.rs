mod action;
mod grid;
mod refresh;
mod stock;
mod trade;

pub use action::{buy_goods, leave_shop, shop_action, shop_action_with_pushes, shop_battle_start};
use grid::{rogue_6_gold_quote, rogue_6_relic_available};
pub use grid::repair_rogue_6_shop_prices;
pub(crate) use grid::{
    project_rogue_6_shelf, refresh_rogue_6_shelf, sync_rogue_6_merchant_shelf,
    sync_rogue_6_scrap_recycle,
};
use refresh::{ROGUE_2_DISCOUNT_RELIC, sync_rogue_2_gold_prices};
pub use refresh::refresh_shop;
pub(crate) use refresh::{
    apply_rogue_2_roll, merchant_roll, offer_rogue_2_refresh_relic, saved_merchant_result,
};
use stock::{
    apply_rogue_3_hammer, band_shop_tickets, draw_tiered_relic, finish_copper_stock,
    finish_graded_stock, finish_grid_stock, finish_travel_stock, present_copper_prices,
    present_investment_prices, ROGUE_3_HAMMER, supplement_copper_stock, supplement_grid_stock,
};
use trade::{research_offer_price, research_shop_permit};
pub(crate) use trade::build_employ_shop;

use crate::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use crate::economy::{NativeResource, ResourceQuote, SpendKind, TradePlan, policy, record_shop_payment};
use crate::runtime::{Decision, RunTxn, pending::PendingQueue};
use crate::rogue_6_relics as relics;
use crate::*;

mod shelf;
pub(crate) use shelf::build_shop_content;

#[derive(Clone,Copy)]
enum ShelfDiscount { Entrance, None, Travel, Named }
type QuoteOffer=fn(&Package,&Record<'_>,&Value,&Value,&str,&str,bool)->RuleResult<Option<i64>>;
type TradeBonus=fn(&mut PlayerState,&crate::Context<'_>,&Record<'_>,&mut Value,&mut Value,i64)->RuleResult;
type RepriceShelf=fn(&Package,&Record<'_>,&Value,&mut [Value],&str,bool);

type PurchaseReceipt=fn(&mut PlayerState,&crate::Context<'_>,&Record<'_>,&mut Value,&mut Value,&mut Value,&str,i64)->RuleResult;
type EndVisit=fn(&mut PlayerState,&mut Value,&str)->RuleResult;
type PostAction=fn(&mut PlayerState,&crate::Context<'_>,i64,&mut Value,&mut Value,&mut Vec<Value>)->RuleResult<bool>;
type StockTier=fn(&Package,&ShelfRules,&mut SeededRng,&mut Vec<(String,i64)>,&std::collections::BTreeSet<&str>,bool,Option<&RunPoolConfig>)->RuleResult;

impl MerchantRules {
    fn sky_visit(self,current:&Value)->bool {
        self.regional_market.is_some_and(|venue|cursor_node(current).is_some_and(|CursorNode{zone_key:zone,index:node,..}| {
            (venue.is_here)(current,&zone,&node)
        }))
    }
}

struct ExtraStock<'a,'p> {
    state:&'a mut PlayerState,pkg:&'a Package,detail:&'a Record<'p>,current:&'a Value,node:&'a Value,
    rules:&'a ShelfRules,relic_pool:&'a [String],pool_config:Option<&'a RunPoolConfig>,
    zone:i64,event_index:i64,refresh_generation:i64,fixed_candle:bool,discs:Vec<String>,
}
type ExtendStock=fn(ExtraStock<'_, '_>,&mut Vec<(String,i64)>,&std::collections::BTreeSet<&str>,&mut SeededRng);
type PresentStock=fn(&Package,&Record<'_>,&Value,&Value,&ShelfRules,&dyn Fn(&str)->bool,&mut [Value],&mut SeededRng);

struct StockView<'a,'p> {
    rules:&'a ShelfRules,state:&'a mut PlayerState,pkg:&'a Package,detail:&'a Record<'p>,current:&'a Value,
    node_type:i64,now:i64,event_index:i64,refresh_generation:i64,refresh_count:i64,
}

#[derive(Clone,Copy)]
struct RegionalMarket {
    is_here: fn(&Value,&str,&str)->bool,
    quote_refresh:fn(&mut PlayerState,&Package,&Value,&Value,bool)->Option<i64>,
    next_generation:fn(&mut PlayerState)->i64,
    stock:fn(&mut PlayerState,&Package,&Value,&Record<'_>,&str,&str,i64,bool,i64)->RuleResult<Value>,
    save:fn(&mut PlayerState,&str,&str,&Value)->RuleResult,
    project:fn(&mut Value,&str,&str,&Value),
    on_purchase:fn(&Value,&mut Value),
    project_refresh:fn(&Package,&Value,&mut Value,i64,bool),
    refresh_currency:&'static str,
}
const SKY_MARKET:RegionalMarket=RegionalMarket {
    is_here:crate::rogue_5_mechanics::is_sky_shop,quote_refresh:crate::rogue_5_mechanics::refresh_quote,
    next_generation:crate::rogue_5_mechanics::next_shop_generation,stock:crate::rogue_5_mechanics::sky_shop_stock,
    save:crate::rogue_5_mechanics::save_sky_shop,project:crate::rogue_5_mechanics::project_sky_shelf,
    on_purchase:crate::rogue_5_mechanics::on_purchase,project_refresh:crate::rogue_5_mechanics::project_refresh_cost,
    refresh_currency:"rogue_5_divinationkit",
};
#[derive(Clone,Copy)]
pub(crate) struct MerchantRules {
    discount:ShelfDiscount,
    dice_refresh:bool,
    initial_job_subset:bool,
    individual_regions:bool,
    graded_collection:bool,
    copper_extensions:bool,
    grid_merchant:bool,
    rarity_price:bool,
    double_ticket_price:bool,
    temporary_ticket:Option<&'static str>,
    refresh_limit:fn(&mut PlayerState,&Package,&Value,&str,bool)->RuleResult<i64>,
    quote_offer:QuoteOffer,
    trade_bonus:Option<TradeBonus>,
    reprice:Option<RepriceShelf>,
    portal_item:Option<&'static str>,
    regional_market:Option<RegionalMarket>,
    loyalty_purchase:Option<PurchaseReceipt>,
    close_visit:Option<EndVisit>,
    finish_venue:Option<PostAction>,
    graded_fill:Option<StockTier>,
    fragment_stock:Option<for<'a> fn(&'a Package,&mut SeededRng)->Option<(&'a str,i64)>>,
    supplement:Option<ExtendStock>,
    present_stock:Option<PresentStock>,
    finish_stock:Option<fn(StockView<'_,'_>,&mut Value)->RuleResult>,
}
const ORDINARY_SHOP:MerchantRules=MerchantRules {
    discount:ShelfDiscount::Entrance,
    dice_refresh:false,initial_job_subset:false,individual_regions:false,graded_collection:false,
    copper_extensions:false,grid_merchant:false,rarity_price:false,double_ticket_price:false,temporary_ticket:None,
    refresh_limit:|_,_,_,_,_|Ok(0),
    quote_offer:posted_quote,trade_bonus:None,reprice:None,portal_item:None,regional_market:None,
    loyalty_purchase:None,close_visit:None,finish_venue:None,graded_fill:None,
    fragment_stock:None,supplement:None,present_stock:None,finish_stock:None,
};
pub(crate) const SHOP_1:MerchantRules=MerchantRules {
    initial_job_subset:true,rarity_price:true,
    loyalty_purchase:Some(|s,p,d,c,u,h,e,n|crate::rogue_1_battle::shop_purchase(s,p,d,c,u,h,e,n)),
    close_visit:Some(crate::rogue_1_battle::leave_shop),..ORDINARY_SHOP
};
pub(crate) const SHOP_2:MerchantRules=MerchantRules {
    discount:ShelfDiscount::None,dice_refresh:true,initial_job_subset:true,
    rarity_price:true,double_ticket_price:true,refresh_limit:|_,_,_,_,_|Ok(1),reprice:Some(reprice_light_offer),
    present_stock:Some(present_investment_prices),..ORDINARY_SHOP
};
pub(crate) const SHOP_3:MerchantRules=MerchantRules {
    discount:ShelfDiscount::Travel,initial_job_subset:true,individual_regions:true,rarity_price:true,
    double_ticket_price:true,refresh_limit:|state,pkg,_,theme,investigation|{
        Ok(native_growth::run(state,pkg,theme,Growth::MerchantRefresh).max(i64::from(investigation)))
    },
    trade_bonus:Some(|state,pkg,_,current,player,_|{
        crate::rogue_3_exchange::grant_trade_hope(state,pkg,current,player,"gift_on_buy");
        Ok(())
    }),reprice:Some(reprice_vision_offer),finish_stock:Some(finish_travel_stock),..ORDINARY_SHOP
};
pub(crate) const SHOP_4:MerchantRules=MerchantRules {
    discount:ShelfDiscount::Named,graded_collection:true,graded_fill:Some(draw_tiered_relic),temporary_ticket:Some("rogue_4_recruit_ticket_temp_6"),
    refresh_limit:|_,_,current,_,_|Ok(i64::from(research_shop_permit(current,"node_update_6"))),
    quote_offer:graded_quote,trade_bonus:Some(|state,pkg,detail,current,player,now|{
        crate::rogue_4_relics::trade_rewards(state,pkg,detail,current,player,true,now)
    }),reprice:Some(reprice_graded_offer),fragment_stock:Some(crate::rogue_4_weights::shop_fragment),
    finish_stock:Some(finish_graded_stock),..ORDINARY_SHOP
};
pub(crate) const SHOP_5:MerchantRules=MerchantRules {
    copper_extensions:true,rarity_price:true,
    refresh_limit:|state,pkg,_,_,_|crate::rogue_5_mechanics::shop_refresh_limit(state,pkg,false),
    trade_bonus:Some(|state,pkg,_,current,player,_|{
        crate::rogue_5_mechanics::trade_hope(state,pkg,current,player,"gift_on_buy");
        Ok(())
    }),portal_item:Some(crate::rogue_5_mechanics::WHISTLE),regional_market:Some(SKY_MARKET),supplement:Some(supplement_copper_stock),
    present_stock:Some(present_copper_prices),finish_stock:Some(finish_copper_stock),..ORDINARY_SHOP
};
pub(crate) const SHOP_6:MerchantRules=MerchantRules {
    grid_merchant:true,discount:ShelfDiscount::None,
    rarity_price:true,double_ticket_price:true,
    refresh_limit:|state,pkg,_,theme,_|{
        Ok(if native_growth::run(state,pkg,theme,Growth::MerchantRefresh)>0 {
            crate::mercenary::hiring_terms(pkg)?.refresh_limit
        } else { 0 })
    },
    supplement:Some(supplement_grid_stock),finish_stock:Some(finish_grid_stock),
    quote_offer:grid_quote,finish_venue:Some(|s,p,n,c,u,events|crate::rogue_6_mechanics::after_action(s,p,n,c,u,events)),..ORDINARY_SHOP
};

impl MerchantRules {
    fn half_stock(self,rules:&ShelfRules,current:&Value,node:&Value,zone:i64,id:&str)->bool {
        match self.discount {
            ShelfDiscount::Entrance=>id=="default_shop",
            ShelfDiscount::None=>false,
            ShelfDiscount::Named=>id==rules.rogue_4_half_shop,
            ShelfDiscount::Travel=>zone==rules.rogue_3_half_zone
                || crate::rogue_3_totem::has_effect(node,"node_effect_G_E2_a")
                || crate::rogue_3_story::portal_variation(current,&zone.to_string())==Some("variation_shop"),
        }
    }

}

fn posted_quote(
    _pkg:&Package,_detail:&Record<'_>,_current:&Value,good:&Value,_theme:&str,_kind:&str,_half:bool,
)->RuleResult<Option<i64>> {
    Ok(good.field_i64("priceCount"))
}

fn graded_quote(
    pkg:&Package,detail:&Record<'_>,current:&Value,good:&Value,theme:&str,kind:&str,half:bool,
)->RuleResult<Option<i64>> {
    if good["priceId"].as_str()==NativeResource::Gold.id(detail) && good["_retainDiscount"].as_f64()!=Some(0.0) {
        return Ok(Some(good["origCost"].as_i64().map_or_else(
            ||good["priceCount"].as_i64().unwrap_or(-1),
            |base|research_offer_price(pkg,detail,current,good["itemId"].str_or_empty(),base,half||good["_retainDiscount"]==0.5),
        )));
    }
    posted_quote(pkg,detail,current,good,theme,kind,half)
}

fn grid_quote(
    pkg:&Package,detail:&Record<'_>,current:&Value,good:&Value,theme:&str,kind:&str,_half:bool,
)->RuleResult<Option<i64>> {
    let item=good["itemId"].str_or_empty();
    if (matches!(kind,"RELIC"|"LEGACY") && !rogue_6_relic_available(detail,current,item))
        || good["priceId"].as_str()!=Some(shop_gold_id(detail,theme).as_str()) {
        return Ok(None);
    }
    let (_,price)=rogue_6_gold_quote(pkg,detail,current,good)
        .or_bad_request("该货位没有已确定的基础报价，当前原包也没有购买标价")?;
    Ok(Some(price))
}

fn reprice_light_offer(pkg:&Package,_detail:&Record<'_>,current:&Value,goods:&mut [Value],item:&str,_half:bool) {
    if item==ROGUE_2_DISCOUNT_RELIC {sync_rogue_2_gold_prices(pkg,current,goods);}
}
fn reprice_vision_offer(pkg:&Package,detail:&Record<'_>,current:&Value,goods:&mut [Value],item:&str,_half:bool) {
    if item==ROGUE_3_HAMMER {apply_rogue_3_hammer(pkg,detail,current,goods);}
}
fn reprice_graded_offer(pkg:&Package,detail:&Record<'_>,current:&Value,goods:&mut [Value],_item:&str,half:bool) {
    let Some(gold) = NativeResource::Gold.id(detail) else { return };
    for good in goods.iter_mut().filter(|good|good["priceId"]==gold && good["_retainDiscount"].as_f64()!=Some(0.0)) {
        if let (Some(id),Some(base))=(good["itemId"].as_str(),good["origCost"].as_i64()) {
            let price=research_offer_price(pkg,detail,current,id,base,half||good["_retainDiscount"]==0.5);
            good["priceCount"]=json!(price);
            good["displayPriceChg"]=json!(price!=base);
        }
    }
}

pub(crate) const ROGUE_6_SCRAP_SHOP: i64 = 2_097_152;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiceShelf { Partial(usize), Full, Premium }

pub(crate) enum ShopRound {
    Direct(i64),
    Dice { result: DiceShelf, previous: Value, generation: i64 },
}

/// 萨卡兹、界园的月队和深入探索，以及黑流树海的实践者列表不继承投资权益。
/// 只限制当前商店，不清除常规行动已获得的奖励或余额。
pub(crate) fn investment_suspended(theme: &str, current: &Value) -> bool {
    policy::of(theme).is_some_and(|rules|rules.bank.suspended(current["game"]["mode"].as_str()))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShelfRules {
    ticket_price: i64,
    relic_price: i64,
    premium_price: i64,
    rogue_3_extra_relic_price: i64,
    rogue_3_vision_price: i64,
    rogue_3_totem_price: i64,
    double_ticket_price: i64,
    rogue_4_temp_ticket_price: i64,
    rarity_price_step: i64,
    first_floor_jobs: Vec<String>,
    premium_slots: usize,
    premium_min_rarity: i64,
    normal_slots: Vec<(String, i64)>,
    rogue_4_slots: Vec<(String, i64)>,
    rogue_3_target: [usize; 2],
    rogue_3_reduced_price_target: usize,
    rogue_3_investigation_target: usize,
    rogue_4_first_target: usize,
    rogue_4_target: usize,
    rogue_4_repeat_tiers: Vec<i64>,
    rogue_4_recycles: i64,
    preferred_ticket_chance: f64,
    sale_ratio: f64,
    rogue_3_half_zone: i64,
    rogue_4_half_shop: String,
    rogue_5_disc_span: [usize; 2],
    rogue_5_candle: String,
    rogue_5_whistle_price: i64,
    rogue_5_shelf_zones: [i64; 2],
    rogue_2_bank_cost_multipliers: Vec<(String, f64)>,
    rogue_2_base_roll_rate: f64,
    rogue_2_refresh_relic_chance: f64,
    rogue_3_invitation_chance: f64,
    rogue_3_invitation_price: i64,
}

fn local_shelf(pkg: &Package) -> RuleResult<&ShelfRules> {
    Ok(&crate::catalog::loaded(pkg)?.shelf)
}

pub(crate) fn decode_shelf(row: &serde_json::Value) -> RuleResult<ShelfRules> {
    let data: ShelfRules = serde_json::from_value(row.clone())
        .map_err(|e| RuleError::internal(format!("data/rlv2.json: merchantShelf: {e}")))?;
    let prices = [data.ticket_price, data.relic_price, data.premium_price, data.rogue_3_extra_relic_price,
        data.rogue_3_vision_price, data.rogue_3_totem_price, data.double_ticket_price, data.rogue_4_temp_ticket_price,
        data.rarity_price_step, data.rogue_5_whistle_price, data.rogue_3_invitation_price];
    let chances = [data.preferred_ticket_chance, data.sale_ratio, data.rogue_3_invitation_chance,
        data.rogue_2_refresh_relic_chance, data.rogue_2_base_roll_rate];
    RuleError::internal_if(prices.iter().any(|&n| n < 0) || data.rarity_price_step <= 0
        || chances.iter().any(|q| !q.is_finite() || !(0.0..=1.0).contains(q))
        || data.rogue_3_target[1].checked_sub(data.rogue_3_target[0]).and_then(|n| n.checked_add(1)).is_none()
        || data.rogue_5_disc_span[0] > data.rogue_5_disc_span[1] || data.rogue_5_shelf_zones[0] > data.rogue_5_shelf_zones[1]
        || data.normal_slots.is_empty() || data.rogue_4_slots.is_empty() || data.rogue_4_repeat_tiers.is_empty()
        || data.normal_slots.iter().chain(&data.rogue_4_slots).any(|(kind, price)| !matches!(kind.as_str(), "relic"|"tool") || *price < 0)
        || data.first_floor_jobs.is_empty()
        || data.rogue_2_bank_cost_multipliers.iter().any(|(id, q)| id.is_empty() || !q.is_finite() || *q <= 0.0),
        "data/rlv2.json: merchantShelf 的货位、价格、抽取范围或比例无效")?;
    Ok(data)
}

pub(crate) fn shop_gold_id(detail: &Record<'_>, _theme: &str) -> String {
    NativeResource::Gold.id(detail).map(str::to_owned).unwrap_or_default()
}

pub(crate) fn is_rogue_6_merchant(node_type: i64) -> bool {
    matches!(node_type, EV_SHOP | EV_BATTLE_SHOP | ROGUE_6_SCRAP_SHOP)
}

pub(crate) struct DiscountTarget<'a> {
    currency: Option<&'a str>,
    rarity: &'a str,
}

impl<'a> DiscountTarget<'a> {
    pub(crate) fn item(detail: &Record<'a>, item: &str, currency: Option<&'a str>) -> Option<Self> {
        let rarity = detail.dict_record("Items", item)?
            .enum_name("Rarity", "enum__Torappu_RoguelikeGameItemRarity")?;
        Some(Self { currency, rarity })
    }

    pub(crate) fn good(detail: &Record<'a>, good: &'a Value) -> Option<Self> {
        Self::item(detail, good["itemId"].as_str()?, good["priceId"].as_str())
    }

    pub(crate) fn matches(&self, buff: &RelicBuff) -> bool {
        buff.key == "shop_discount_rarity"
            && buff.label_value("id") == self.currency
            && buff.label_value("rarity") == Some(self.rarity)
    }
}

pub(crate) fn find_shop_event(pending: &[Value]) -> Option<usize> {
    if pending_has_copper(pending) {
        return None;
    }
    pending.iter().position(|event| {
        matches!(
            event.get("type").and_then(Value::as_str),
            Some("BATTLE_SHOP") | Some("SHOP")
        )
    })
}

fn pending_has_copper(pending: &[Value]) -> bool {
    pending.iter().any(|event| event["type"].as_str() == Some("CHANGE_COPPER"))
}

/// 商店战尚未结算时，所有商店/银行动作都必须停在规则层，避免零价拿货或
/// 在 BATTLE_REWARD 期间继续改商店状态。
pub(crate) fn pending_has_battle(pending: &[Value]) -> bool {
    pending.iter().any(|event| {
        matches!(
            event.get("type").and_then(Value::as_str),
            Some("BATTLE") | Some("BATTLE_REWARD")
        )
    })
}

fn shop_content_key(event: &Value) -> Option<&'static str> {
    let content = event.get("content")?;
    if content.get("battleShop").is_some() {
        Some("battleShop")
    } else if content.get("shop").is_some() {
        Some("shop")
    } else {
        None
    }
}

pub(crate) fn shop_content(event: &Value) -> Option<Value> {
    let key = shop_content_key(event)?;
    event
        .get("content")
        .and_then(|content| content.get(key))
        .cloned()
}

pub(crate) fn replace_shop_content(event: &mut Value, shop: Value) {
    if let Some(key) = shop_content_key(event) {
        event["content"][key] = shop;
    }
}

pub(crate) fn rebuild_shop_for_event(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    detail: &Record<'_>,
    current: &Value,
    event_index: i64,
    round: ShopRound,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Option<Value>> {
    let Some(CursorNode { zone, node, .. }) = cursor_node(current) else {
        return Ok(None);
    };
    let reward_keys = state
        .get(&["rlv2", "outer", theme, "bank", "reward"])
        .and_then(|value| {
            value
                .as_object()
                .map(|rewards| rewards.keys().cloned().collect::<Vec<_>>())
        })
        .unwrap_or_default();
    let mut shop = build_shop_content(
        state,
        detail,
        pkg,
        current,
        theme,
        zone,
        node,
        &reward_keys,
        now,
        event_index,
        round,
        pool_config,
    )?;
    shop["refreshCnt"] = json!(0);
    shop["showRefresh"] = json!(true);
    Ok(Some(shop))
}
