use crate::rlv2::common::RunSection;
use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use super::economy::{NativeResource, ResourceQuote, SpendKind, TradePlan, policy, record_shop_payment};
use super::runtime::{Decision, RunTxn, pending::{EventId, PendingQueue}};
use super::random::{RngDomain, RunRandom};
use super::rogue_6_relics as relics;
use super::*;


/// Event numbers bind an already-created visit; they never determine its roll.
fn shop_site(zone:i64,node:&Value)->String{
    let identity=node["index"].as_str().map(str::to_owned).or_else(||node["index"].as_i64().map(|n|n.to_string()))
        .or_else(||Some(format!("{}:{}",node["pos"]["x"].as_i64()?,node["pos"]["y"].as_i64()?)))
        .unwrap_or_else(||"attached".into());
    format!("{zone}:{identity}")
}

pub(in crate::rlv2) fn register_visit(state:&mut PlayerState,theme:&str,site:&str,event:i64)->RuleResult<String>{
    let event=event.to_string();
    let binding=["rlv2","run","merchantEvents",theme,event.as_str()];
    if let Some(anchor)=crate::ext::ext_get(state,&binding).and_then(|a|a.as_str().map(str::to_owned)) {return Ok(anchor);}
    let site_count=["rlv2","run","merchantVisits",theme,site];
    let ordinal=crate::ext::ext_get_i64(state,&site_count).unwrap_or(0).checked_add(1).or_internal("商店到访次数超出范围")?;
    let anchor=format!("{site}#{ordinal}");
    crate::ext::ext_set_i64(state,&site_count,ordinal)?;
    crate::ext::ext_set(state,&binding,json!(anchor))?;
    Ok(anchor)
}

fn shelf_draws(state: &mut PlayerState, theme: &str, anchor: String, generation: i64)
    -> RuleResult<impl Fn(&str) -> u64 + use<>>
{
    let root = RunRandom::load(state)?;
    let theme = theme.to_owned();
    let revision = generation.to_string();
    Ok(move |purpose: &str| root.derive(RngDomain::Shop, &[&theme, &anchor, &revision, purpose]))
}

/// A shelf refresh advances its original visit even when the refresh is free.
#[derive(Clone, Copy)]
pub(in crate::rlv2) struct ShelfGeneration { pub(super) event: i64, pub(super) revision: i64 }

impl ShelfGeneration {
    pub(in crate::rlv2) fn opening(event: i64) -> Self { Self { event, revision: 0 } }
    fn advance(state: &mut PlayerState, theme: &str, id: &EventId, event: i64) -> RuleResult<Self> {
        Ok(Self { event, revision: next_shelf_revision(state, theme, id)? })
    }

    pub(in crate::rlv2) fn rolls(self, state: &mut PlayerState, theme: &str, site: &str) -> RuleResult<impl Fn(&str) -> u64 + use<>> {
        let anchor = register_visit(state, theme, site, self.event)?;
        shelf_draws(state, theme, anchor, self.revision)
    }
}

fn next_shelf_revision(state: &mut PlayerState, theme: &str, visit: &EventId) -> RuleResult<i64> {
    let path = ["rlv2", "run", "merchantShelfRevision", theme, visit.as_str()];
    let revision = crate::ext::ext_get_i64(state, &path).unwrap_or(0).checked_add(1)
        .or_internal("商店刷新次数超出范围")?;
    crate::ext::ext_set_i64(state, &path, revision)?;
    Ok(revision)
}

pub(in crate::rlv2) fn visit_draw(state:&mut PlayerState,current:&Value,theme:&str,event:i64,generation:i64,purpose:&str)->RuleResult<u64>{
    let site=cursor_node(current).map(|c|shop_site(c.zone,c.node)).unwrap_or_else(||"attached".into());
    let anchor=register_visit(state,theme,&site,event)?;
    Ok(shelf_draws(state, theme, anchor, generation)?(purpose))
}

#[derive(Clone,Copy)]
enum ShelfDiscount { Entrance, None, Travel, Named }
#[derive(Clone,Copy)]
enum ShelfArchive { LegacyRarity, Conditions, None }
type QuoteOffer=fn(&Package,&Record<'_>,&Value,&Value,&str,&str,bool)->RuleResult<Option<i64>>;
type TradeBonus=fn(&mut PlayerState,&crate::Context<'_>,&Record<'_>,&mut Value,&mut Value,i64)->RuleResult;
type RepriceShelf=fn(&Package,&Record<'_>,&Value,&mut [Value],&str,bool);


type PurchaseReceipt=fn(&mut PlayerState,&crate::Context<'_>,&Record<'_>,&mut Value,&mut Value,&mut Value,&str,i64)->RuleResult;
type EndVisit=fn(&mut PlayerState,&mut Value,&str)->RuleResult;
type PostAction=fn(&mut PlayerState,&crate::Context<'_>,i64,&mut Value,&mut Value,&mut Vec<Value>)->RuleResult<bool>;
type RelicSource=fn(&mut PlayerState,&Package,&Record<'_>,&Value)->Vec<String>;
type StockTier=fn(&Package,&Value,&ShelfRules,&mut SeededRng,&mut Vec<(String,i64)>,&std::collections::BTreeSet<&str>,bool,Option<&RunPoolConfig>)->RuleResult;

fn draw_tiered_relic(
    pkg:&Package,current:&Value,rules:&ShelfRules,rng:&mut SeededRng,specs:&mut Vec<(String,i64)>,
    locked:&std::collections::BTreeSet<&str>,rare_refresh:bool,pool_config:Option<&RunPoolConfig>,
)->RuleResult {
    let mut rarity=super::rogue_4_weights::shop_relic_tier(pkg,rng)?;
    if rare_refresh {rarity=rarity.max(super::rogue_4_weights::shop_relic_tier(pkg,rng)?);}
    for tier in std::iter::once(rarity).chain(rules.rogue_4_repeat_tiers.iter().copied()) {
        let candidates=super::rogue_4_mechanics::relic_candidates(pkg,current,tier..=tier).unwrap_or_default();
        let available=candidates.into_iter().filter(|id|!locked.contains(*id)&&specs.iter().all(|(selected,_)|selected!=id))
            .map(str::to_owned).collect::<Vec<_>>();
        if let Some(i)=pool_index(rng,&available,pool_config,PoolKind::ItemRelic) {
            specs.push((available[i].clone(),tier*rules.rarity_price_step));
            break;
        }
    }
    Ok(())
}

fn play_merchant_dice(pkg:&Package,quote:&ResourceQuote,player:&mut Value,current:&mut Value)->RuleResult {
    let before=super::rogue_2_commission::resource(player,current);
    quote.pay_parts(player,current)?;
    super::rogue_2_combat::on_spend_dice(pkg,current,1);
    super::rogue_2_modes::progress(pkg,current,player,"ITEM_COST","DICE_POINT",1);
    super::rogue_2_commission::resources(player,current,before);
    Ok(())
}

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
    zone:i64,copper_seed:u64,refresh_generation:i64,fixed_candle:bool,discs:Vec<String>,
}
type ExtendStock=fn(ExtraStock<'_, '_>,&mut Vec<(String,i64)>,&std::collections::BTreeSet<&str>,&mut SeededRng);
type PresentStock=fn(&Package,&Record<'_>,&Value,&Value,&ShelfRules,&dyn Fn(&str)->bool,&mut [Value],&mut SeededRng);

struct StockView<'a,'p> {
    rules:&'a ShelfRules,state:&'a mut PlayerState,pkg:&'a Package,detail:&'a Record<'p>,current:&'a Value,
    now:i64,invitation_seed:u64,half:bool,refresh_count:i64,
}

fn present_copper_prices(pkg:&Package,detail:&Record<'_>,current:&Value,node:&Value,
    _rules:&ShelfRules,_has:&dyn Fn(&str)->bool,goods:&mut [Value],rng:&mut SeededRng,
) {
    if node.is_object() {
        super::rogue_5_mechanics::discount_shop(pkg, detail, current, goods, rng);
    }
    quote_midday_merchant(pkg, detail, current, goods);
}

// The native second tier prices all ordinary merchant goods. The other
// tiers do not specify the rare shelf slots or the free-offer probability.
fn quote_midday_merchant(pkg: &Package, detail: &Record<'_>, current: &Value, goods: &mut [Value]) {
    let active = current["module"]["wrath"]["wraths"].array_items()
        .filter_map(Value::as_str).find_map(|id| {
            let row = super::difficulty_effects::module_row(pkg, "rogue_5", "Wrath", "WrathData", id)?;
            (row.nonempty_str("Group") == Some("rogue_5_wrath_3")).then_some(row)
        });
    let Some(row) = active.filter(|row| {
        row.i64("Level") == Some(2) && row.bool("IsPacified") != Some(true)
    }) else { return; };
    let Some(percent) = row.nonempty_str("FunctionDesc")
        .and_then(|s| s.strip_prefix("诡意行商商品售价提升"))
        .and_then(|s| s.strip_suffix(['％', '%']))
        .and_then(|s| s.parse::<i64>().ok()).filter(|n| (1..=100).contains(n))
    else { return; };
    let Some(gold) = NativeResource::Gold.id(detail) else { return; };
    for good in goods.iter_mut().filter(|good| good["priceId"].as_str() == Some(gold)) {
        let Some(price) = good["priceCount"].as_i64().filter(|&price| price > 0) else { continue; };
        // Keep the shop's existing ceiling of a fractional posted price.
        let Some(next) = price.checked_mul(100 + percent).and_then(|n| n.checked_add(99)).map(|n| n / 100)
        else { continue; };
        good["priceCount"] = json!(next);
        good["displayPriceChg"] = json!(good["origCost"].as_i64() != Some(next));
    }
}
fn present_investment_prices(pkg:&Package,_detail:&Record<'_>,current:&Value,_node:&Value,
    rules:&ShelfRules,has:&dyn Fn(&str)->bool,goods:&mut [Value],rng:&mut SeededRng,
) {
    let mut slots:Vec<_>=(0..goods.len()).collect();
    for (reward,ratio) in &rules.rogue_2_bank_cost_multipliers {
        if has(reward)&&!slots.is_empty() {
            let index=slots.swap_remove(rng_below(rng,slots.len()));
            goods[index]["_retainDiscount"]=json!(ratio);
        }
    }
    sync_rogue_2_gold_prices(pkg,current,goods);
}
fn finish_travel_stock(view:StockView<'_,'_>,shop:&mut Value) {
    configure_rogue_3_shop(view.rules,view.state,view.detail,view.current,shop,view.now,view.invitation_seed,view.half);
    if let Some(goods)=shop["goods"].as_array_mut(){apply_rogue_3_hammer(view.pkg,view.detail,view.current,goods);}
}
fn finish_copper_stock(view:StockView<'_,'_>,shop:&mut Value) {
    super::rogue_5_mechanics::project_refresh_cost(view.pkg,view.current,shop,view.refresh_count,false);
}
fn finish_graded_stock(view:StockView<'_,'_>,shop:&mut Value) {
    let enabled=research_shop_permit(view.current,"node_update_7");
    shop["recycleCount"]=json!(if enabled{view.rules.rogue_4_recycles}else{0});
    sync_rogue_4_recycle(shop,view.current,view.detail);
}

#[derive(Clone,Copy)]
struct RegionalMarket {
    is_here: fn(&Value,&str,&str)->bool,
    stock:fn(&mut PlayerState,&Package,&Value,&Record<'_>,&str,&str,i64,ShelfGeneration,bool,i64)->RuleResult<Value>,
    save:fn(&mut PlayerState,&str,&str,&Value)->RuleResult,
    project:fn(&mut Value,&str,&str,&Value),
    on_purchase:fn(&Value,&mut Value),
    project_refresh:fn(&Package,&Value,&mut Value,i64,bool),
    refresh_currency:&'static str,
}
const SKY_MARKET:RegionalMarket=RegionalMarket {
    is_here:super::rogue_5_mechanics::is_sky_shop,stock:super::rogue_5_mechanics::sky_shop_stock,
    save:super::rogue_5_mechanics::save_sky_shop,project:super::rogue_5_mechanics::project_sky_shelf,
    on_purchase:super::rogue_5_mechanics::on_purchase,project_refresh:super::rogue_5_mechanics::project_refresh_cost,
    refresh_currency:"rogue_5_divinationkit",
};
#[derive(Clone,Copy)]
pub(in crate::rlv2) struct MerchantRules {
    normal_shelf:bool,
    discount:ShelfDiscount,
    archive:ShelfArchive,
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
    archive_stock:Option<RelicSource>,
    graded_fill:Option<StockTier>,
    fragment_stock:Option<for<'a> fn(&'a Package,&mut SeededRng)->Option<(&'a str,i64)>>,
    supplement:Option<ExtendStock>,
    present_stock:Option<PresentStock>,
    finish_stock:Option<fn(StockView<'_,'_>,&mut Value)>,
}
const ORDINARY_SHOP:MerchantRules=MerchantRules {
    normal_shelf:true,discount:ShelfDiscount::Entrance,archive:ShelfArchive::Conditions,
    dice_refresh:false,initial_job_subset:false,individual_regions:false,graded_collection:false,
    copper_extensions:false,grid_merchant:false,rarity_price:false,double_ticket_price:false,temporary_ticket:None,
    refresh_limit:|_,_,_,_,_|Ok(0),
    quote_offer:posted_quote,trade_bonus:None,reprice:None,portal_item:None,regional_market:None,
    loyalty_purchase:None,close_visit:None,finish_venue:None,archive_stock:None,graded_fill:None,
    fragment_stock:None,supplement:None,present_stock:None,finish_stock:None,
};
pub(in crate::rlv2) const SHOP_1:MerchantRules=MerchantRules {
    archive:ShelfArchive::LegacyRarity,initial_job_subset:true,
    loyalty_purchase:Some(|s,p,d,c,u,h,e,n|super::rogue_1_battle::shop_purchase(s,p,d,c,u,h,e,n)),
    close_visit:Some(super::rogue_1_battle::leave_shop),..ORDINARY_SHOP
};
pub(in crate::rlv2) const SHOP_2:MerchantRules=MerchantRules {
    discount:ShelfDiscount::None,archive:ShelfArchive::None,dice_refresh:true,initial_job_subset:true,
    rarity_price:true,double_ticket_price:true,refresh_limit:|_,_,_,_,_|Ok(1),reprice:Some(reprice_light_offer),
    archive_stock:Some(|s,p,d,c|super::rogue_2_archive::pool(s,p,d,c,"relic").into_iter().collect()),
    present_stock:Some(present_investment_prices),..ORDINARY_SHOP
};
pub(in crate::rlv2) const SHOP_3:MerchantRules=MerchantRules {
    discount:ShelfDiscount::Travel,initial_job_subset:true,individual_regions:true,rarity_price:true,
    double_ticket_price:true,refresh_limit:|state,pkg,_,theme,investigation|{
        Ok(native_growth::run(state,pkg,theme,Growth::MerchantRefresh).max(i64::from(investigation)))
    },
    trade_bonus:Some(|_,pkg,_,current,player,_|{
        super::rogue_3_exchange::grant_trade_hope(pkg,current,player,"gift_on_buy");
        Ok(())
    }),reprice:Some(reprice_vision_offer),finish_stock:Some(finish_travel_stock),..ORDINARY_SHOP
};
pub(in crate::rlv2) const SHOP_4:MerchantRules=MerchantRules {
    discount:ShelfDiscount::Named,graded_collection:true,graded_fill:Some(draw_tiered_relic),temporary_ticket:Some("rogue_4_recruit_ticket_temp_6"),
    refresh_limit:|_,_,current,_,_|Ok(i64::from(research_shop_permit(current,"node_update_6"))),
    quote_offer:posted_quote,trade_bonus:Some(|state,pkg,detail,current,player,now|{
        super::rogue_4_relics::trade_rewards(state,pkg,detail,current,player,true,now)
    }),reprice:Some(reprice_graded_offer),fragment_stock:Some(super::rogue_4_weights::shop_fragment),
    finish_stock:Some(finish_graded_stock),..ORDINARY_SHOP
};
pub(in crate::rlv2) const SHOP_5:MerchantRules=MerchantRules {
    copper_extensions:true,rarity_price:true,
    refresh_limit:|state,pkg,_,_,_|super::rogue_5_mechanics::shop_refresh_limit(state,pkg,false),
    trade_bonus:Some(|_,pkg,_,current,player,_|{
        super::rogue_5_mechanics::trade_hope(pkg,current,player,"gift_on_buy");
        Ok(())
    }),portal_item:Some(super::rogue_5_mechanics::WHISTLE),regional_market:Some(SKY_MARKET),supplement:Some(supplement_copper_stock),
    present_stock:Some(present_copper_prices),finish_stock:Some(finish_copper_stock),..ORDINARY_SHOP
};
pub(in crate::rlv2) const SHOP_6:MerchantRules=MerchantRules {
    normal_shelf:false,grid_merchant:true,discount:ShelfDiscount::None,archive:ShelfArchive::None,
    quote_offer:grid_quote,finish_venue:Some(|s,p,n,c,u,events|super::rogue_6_mechanics::after_action(s,p,n,c,u,events)),..ORDINARY_SHOP
};

impl MerchantRules {
    fn half_stock(self,rules:&ShelfRules,current:&Value,node:&Value,zone:i64,id:&str)->bool {
        match self.discount {
            ShelfDiscount::Entrance=>id=="default_shop",
            ShelfDiscount::None=>false,
            ShelfDiscount::Named=>id==rules.rogue_4_half_shop,
            ShelfDiscount::Travel=>zone==rules.rogue_3_half_zone
                || super::rogue_3_totem::has_effect(node,"node_effect_G_E2_a")
                || super::rogue_3_story::portal_variation(current,&zone.to_string())==Some("variation_shop"),
        }
    }

    fn is_locked(self,archive:&Value,id:&str,item:Record<'_>)->bool {
        match self.archive {
            ShelfArchive::None=>false,
            ShelfArchive::LegacyRarity=>!super::rogue_1_battle::relic_unlocked(
                    archive[id]["state"].as_i64(),item.str("UnlockCondDesc"))
                || !(2..=4).contains(&item.i64_or_zero("Rarity")),
            ShelfArchive::Conditions=>item.i64("Type")==Some(9)
                && super::rogue_4_mechanics::relic_upgrade(id).is_none()
                && item.str("UnlockCondDesc").is_some_and(|desc|!desc.trim().is_empty())
                && archive[id]["state"].i64_or_zero()<1,
        }
    }
}

/// A shelf is an offer: validity is checked at purchase, its price is not rolled
/// or reconstructed. The mark is explicit; e.g. 1 × a discount can still round to 1.
struct PublishedPrice;
impl PublishedPrice {
    fn amount(good: &Value) -> Option<i64> {good.field_i64("priceCount").filter(|n| *n >= 0)}
    fn post(good: &mut Value, amount: i64, marked: bool) {
        good["priceCount"] = json!(amount);
        good["displayPriceChg"] = json!(marked);
    }
}
fn posted_quote(
    _pkg:&Package,_detail:&Record<'_>,_current:&Value,good:&Value,_theme:&str,_kind:&str,_half:bool,
)->RuleResult<Option<i64>> {
    Ok(PublishedPrice::amount(good))
}

fn grid_quote(
    _pkg:&Package,detail:&Record<'_>,current:&Value,good:&Value,theme:&str,kind:&str,_half:bool,
)->RuleResult<Option<i64>> {
    let item=good["itemId"].str_or_empty();
    if (matches!(kind,"RELIC"|"LEGACY") && !rogue_6_relic_available(detail,current,item))
        || good["priceId"].as_str()!=Some(shop_gold_id(detail,theme).as_str()) {
        return Ok(None);
    }
    Ok(PublishedPrice::amount(good))
}

fn reprice_light_offer(pkg:&Package,_detail:&Record<'_>,current:&Value,goods:&mut [Value],item:&str,_half:bool) {
    if item==ROGUE_2_DISCOUNT_RELIC {sync_rogue_2_gold_prices(pkg,current,goods);}
}
fn reprice_vision_offer(pkg:&Package,detail:&Record<'_>,current:&Value,goods:&mut [Value],item:&str,_half:bool) {
    if item==ROGUE_3_HAMMER {apply_rogue_3_hammer(pkg,detail,current,goods);}
}
fn reprice_graded_offer(pkg:&Package,detail:&Record<'_>,current:&Value,goods:&mut [Value],_item:&str,half:bool) {
    let Some(gold) = NativeResource::Gold.id(detail) else { return };
    for good in goods.iter_mut().filter(|good|good["count"].i64_or_zero()>0 && good["priceId"]==gold && good["_retainDiscount"].as_f64()!=Some(0.0)) {
        if let (Some(id),Some(base))=(good["itemId"].as_str(),good["origCost"].as_i64()) {
            let fixed_half = half || good["_retainDiscount"] == 0.5;
            let price = research_offer_price(pkg,detail,current,id,base,fixed_half);
            PublishedPrice::post(good, price, fixed_half || price != base);
        }
    }
}

pub(super) const ROGUE_6_SCRAP_SHOP: i64 = 2_097_152;

pub(super) fn build_employ_shop(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    zone: i64,
    node: &Value,
    event: i64,
    previous: Option<Value>,
) -> RuleResult<Value> {
    if !pkg.allows_custom_rlv2_rules() {
        if let Some(old) = previous.as_ref().filter(|s| s["goods"].is_array()) {
            return Ok(old.clone());
        }
    }
    let terms = super::mercenary::hiring_terms(pkg)?;
    let mut shop = previous.unwrap_or_else(|| {
        json!({
        "id": format!("zone_{zone}_shop"),
        "bank": {"open": false, "canPut": false, "canWithdraw": false, "withdraw": 0, "cost": 0},
        "canBattle": false, "hasBoss": false, "recycleCount": 0,
        "refreshMethod": "direct", "showRefresh": true, "refreshCnt": terms.refresh_limit,
        "refreshCost": super::mercenary::refresh_cost(pkg, current, super::mercenary::NODE, terms.refresh_step),
        "hasBuyLimit": true, "buyLimit": terms.purchase_limit,
        })
    });
    // 每次进店换名单；同一地图节点的限购与付费刷新余额保持不变。
    register_visit(state,"rogue_6",&shop_site(zone,node),event)?;
    shop["goods"] = json!(employ_goods(state, pkg, detail, current, event, 0)?);
    Ok(shop)
}

fn employ_goods(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    event: i64,
    generation: i64,
) -> RuleResult<Vec<Value>> {
    let gold = shop_gold_id(detail, "rogue_6");
    let discounted = native_growth::run(state, pkg, "rogue_6", Growth::DiscountEmploy) > 0;
    let seed=visit_draw(state,current,"rogue_6",event,generation,"employment")?;
    super::mercenary::goods(pkg, detail, current, &gold, seed, discounted)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DiceShelf { Partial(usize), Full, Premium }

pub(super) enum ShopRound {
    Direct(i64),
    Dice(DiceShelf, i64),
}

struct MerchantDice {
    group: String,
    bands: std::collections::BTreeMap<i64, DiceShelf>,
}

fn merchant_dice(pkg: &Package) -> RuleResult<MerchantDice> {
    let rows = pkg.rogue_module("rogue_2").and_then(|m| m.table("Dice"))
        .and_then(|d| d.list("DiceEvents")).or_bad_request("水月原包缺少骰子事件")?;
    let mut group = None;
    let mut bands = std::collections::BTreeMap::new();
    for row in rows.records().filter_map(|entry| entry.table("Value"))
        .filter(|row| row.str("DiceEndingScene") == Some("诡意行商")) {
        let id = row.nonempty_str("DiceGroupId").or_bad_request("诡意行商原包骰子分组为空")?;
        RuleError::reject_if(group.replace(id).is_some_and(|old| old != id), "诡意行商原包骰子分组不唯一")?;
        let bound = row.i64("DicePointMax").filter(|n| *n > 0).or_bad_request("原包商店骰点范围无效")?;
        let text = row.str("ResultDesc").unwrap_or_default();
        let outcome = if let Some(n) = text.strip_prefix("坎诺特拿出了").and_then(|s| s.strip_suffix("件新的货物")) {
            let count = match n {
                "一" => Some(1), "二" | "两" => Some(2), "三" => Some(3), "四" => Some(4), "五" => Some(5),
                "六" => Some(6), "七" => Some(7), "八" => Some(8), "九" => Some(9), "十" => Some(10),
                _ => n.parse::<usize>().ok().filter(|v| *v > 0),
            }.or_bad_request("原包骰子文字未指定有效换货数量")?;
            DiceShelf::Partial(count)
        } else if text == "坎诺特愿意展示一批新到的货物" {
            DiceShelf::Full
        } else if text == "坎诺特愿意为你提供一点“高级货”" {
            DiceShelf::Premium
        } else {
            return Err(RuleError::bad_request("无法从原包文字确定商店骰子换货方式"));
        };
        RuleError::reject_if(bands.insert(bound, outcome).is_some(), "原包商店骰点档位不唯一")?;
    }
    let group = group.or_bad_request("原包缺少诡意行商骰子事件")?.to_owned();
    Ok(MerchantDice { group, bands })
}

pub(super) fn saved_merchant_result(pkg: &Package, result: &Value) -> bool {
    let Ok(rule) = merchant_dice(pkg) else { return false };
    if result.field_str("diceRuleGroupId") != Some(rule.group.as_str()) {
        return false;
    }
    let Some(roll) = result.field_i64("diceRoll").filter(|&roll| roll > 0) else { return false };
    let Some((&upper, _)) = rule.bands.range(roll..).next() else { return false };
    result.field_str("diceEventId").filter(|id| !id.is_empty()).is_none_or(|id| {
        pkg.rogue_module(crate::rlv2::runtime::profile::Topic::Rogue2.id()).and_then(|module| module.table("Dice"))
            .and_then(|dice| dice.dict_record("DiceEvents", id)).is_some_and(|row| {
                row.str("DiceGroupId") == Some(rule.group.as_str()) && row.i64("DicePointMax") == Some(upper)
            })
    })
}

pub(super) fn merchant_roll(pkg: &Package, roll: i64) -> RuleResult<DiceShelf> {
    let dice = merchant_dice(pkg)?;
    (roll > 0).then(|| dice.bands.range(roll..).next()).flatten().map(|(_, outcome)| *outcome)
        .or_bad_request("商店骰点没有对应的原包档位")
}

/// 萨卡兹、界园的月队和深入探索，以及黑流树海的实践者列表不继承投资权益。
/// 只限制当前商店，不清除常规行动已获得的奖励或余额。
pub(super) fn investment_suspended(theme: &str, current: &Value) -> bool {
    policy::of(theme).is_some_and(|rules|rules.bank.suspended(current["game"]["mode"].as_str()))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::rlv2) struct ShelfRules {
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
    if !pkg.allows_custom_rlv2_rules() {
        return Err(RuleError::bad_request("当前原包没有行商基础进货和购买定价表；已有货架保持不变"));
    }
    Ok(&crate::rlv2::catalog::loaded(pkg)?.shelf)
}

pub(in crate::rlv2) fn decode_shelf(row: &serde_json::Value) -> RuleResult<ShelfRules> {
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


fn supplement_copper_stock(stock:ExtraStock<'_,'_>,specs:&mut Vec<(String,i64)>,locked:&std::collections::BTreeSet<&str>,rng:&mut SeededRng){
    let ExtraStock{state,pkg,detail,current,node,rules,relic_pool,pool_config,zone,copper_seed,refresh_generation,fixed_candle,discs}=stock;
    super::rogue_5_mechanics::upgrade_shop_relics(
        pkg, detail, current, specs, relic_pool, pool_config, rng,
    );
    if (rules.rogue_5_shelf_zones[0]..=rules.rogue_5_shelf_zones[1]).contains(&zone) {
        if fixed_candle {
            let candidates: Vec<_> = discs.into_iter()
                .filter(|id| !locked.contains(id.as_str())
                    && !has_relic(current, id)
                    && detail.dict_record("Items", id).is_some())
                .collect();
            if let Some(i) = pool_index(rng, &candidates, pool_config, PoolKind::ItemRelic) {
                let disc = (candidates[i].clone(), rules.relic_price);
                if let Some(slot) = specs.iter_mut().find(|(id, _)| id.starts_with("rogue_5_relic_")) {
                    *slot = disc;
                } else {
                    specs.push(disc);
                }
            }
        }
        if zone > 1 && node.is_object() && refresh_generation == 0
            && detail.dict_record("Items", super::rogue_5_mechanics::WHISTLE).is_some()
            && super::rogue_5_mechanics::offer_whistle(state, current)
        {
            specs.push((super::rogue_5_mechanics::WHISTLE.into(), rules.rogue_5_whistle_price));
        }
        if fixed_candle && detail.dict_record("Items", &rules.rogue_5_candle).is_some() && !has_relic(current, &rules.rogue_5_candle) {
            specs.push((rules.rogue_5_candle.clone(), rules.relic_price));
        }
        if let Some(coin) = super::rogue_5_copper::stock_coin(detail, copper_seed as i64, "shop-copper", false) {
            specs.push(coin);
        }
    }
}

pub(super) fn build_shop_content(
    state: &mut PlayerState,
    detail: &Record<'_>,
    pkg: &Package,
    current: &Value,
    theme: &str,
    zone: i64,
    node: &Value,
    reward_keys: &[String],
    now: i64,
    event_index: i64,
    round: ShopRound,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Value> {
    let profile=policy::require(theme)?;
    let merchant=profile.shop;
    if !merchant.normal_shelf {
        return Err(RuleError::bad_request("当前主题没有可生成的指定行商货架"));
    }
    let rules = local_shelf(pkg)?;
    let gold_id = NativeResource::Gold.require(detail)?;
    let (refresh_generation, high_roll) = match round {
        ShopRound::Direct(n) => (n, false),
        ShopRound::Dice(result, revision) => (revision, result == DiceShelf::Premium),
    };
    let investigation=merchant.individual_regions && current["game"]["mode"]=="CHALLENGE";
    let investment=!investigation && profile.bank.visible_investment(current["game"]["mode"].as_str());
    let has = |key: &str| investment && reward_keys.iter().any(|reward| reward == key);
    let attached = node.field_array("attach").is_some_and(|attach| !attach.is_empty());
    let id = if attached {
        String::from("default_shop")
    } else {
        format!("zone_{zone}_shop")
    };
    let half=merchant.half_stock(rules,current,node,zone,&id);
    let anchor=register_visit(state,theme,&shop_site(zone,node),event_index)?;
    let shelf_roll = shelf_draws(state, theme, anchor, refresh_generation)?;
    let mut rng = SeededRng::new(shelf_roll("stock"));
    let locked=if !investigation && !matches!(merchant.archive,ShelfArchive::None) {
        let archive=state.get(&["rlv2","outer",theme,"collect","relic"]).unwrap_or_default();
        dtnext_data::record::key_values(detail.list("Items"))
            .filter_map(|(id,item)|merchant.is_locked(&archive,id,item).then_some(id))
            .collect::<std::collections::BTreeSet<_>>()
    } else {Default::default()};
    // 低点只局部换货，先排除旧货架（含售罄商品），避免抽到原物或货位互换。
    let previous = if merchant.dice_refresh && matches!(round, ShopRound::Dice(DiceShelf::Partial(_), _)) {
        let event = format!("e_{event_index}");
        current["player"]["pending"].array_items()
            .find(|entry| entry["index"].as_str() == Some(event.as_str()))
            .and_then(shop_content)
    } else {
        None
    };
    let available = |id: &str| !previous.as_ref().is_some_and(|shop| {
        let base = content::base_relic_id(pkg, theme, id);
        shop["goods"].array_items().filter_map(|good| good.field_str("itemId"))
            .any(|id| content::base_relic_id(pkg, theme, id) == base)
    });
    let live_family = |id: &str| {
        content::resolve_relic_family(pkg, current, id).is_none()
            || (content::base_relic_id(pkg, theme, id) == id && !content::has_relic_family(pkg, current, id))
    };
    let fixed_candle = merchant.copper_extensions && zone == 1 && node.is_object();
    let discs: Vec<_> = if fixed_candle {
        dtnext_data::record::key_values(detail.list("Items")).filter_map(|(id, _)| {
            let n = id.strip_prefix("rogue_5_relic_legacy_")?.parse::<usize>().ok()?;
            (rules.rogue_5_disc_span[0]..=rules.rogue_5_disc_span[1]).contains(&n).then(|| (n, id))
        }).collect::<std::collections::BTreeMap<_, _>>().into_values().map(str::to_owned).collect()
    } else {
        Vec::new()
    };
    let relic_pool=if let Some(archived_stock)=merchant.archive_stock {
        archived_stock(state,pkg,detail,current).into_iter().filter(|id|available(id) && live_family(id)).collect()
    } else if merchant.graded_collection {
        Vec::new()
    } else {
        item_pool(detail, theme, "relic").into_iter()
            .filter(|id| !locked.contains(id.as_str())
                && !(fixed_candle && (id == &rules.rogue_5_candle || discs.contains(id)))
                && !has_relic(current, id)
                && live_family(id))
            .collect()
    };
    let draw = |kind: &str| {
        if kind == "relic" {
            return relic_pool.clone();
        }
        if kind=="ticket" && merchant.copper_extensions {
            return recruit::profession_tickets(detail, theme);
        }
        item_pool(detail, theme, kind).into_iter().filter(|id| available(id)).collect()
    };
    let mut specs: Vec<(String, i64)> = Vec::new();
    let tiered=merchant.graded_collection;
    let preferred = if (merchant.graded_collection || merchant.copper_extensions) && node.is_object() {
        let preferred = band_shop_tickets(pkg, current, detail, theme, "pool_recruit_2",
            merchant.temporary_ticket, merchant.copper_extensions);
        if preferred.is_empty() && merchant.copper_extensions {
            // The existing Jieyuan shelf used both names for its one recruit
            // slot; keep its compatibility path without creating another slot.
            band_shop_tickets(pkg, current, detail, theme, "pool_shop_upgrade", None, true)
        } else {
            preferred
        }
    } else {
        Vec::new()
    };
    // The observed Jieyuan preference already uses this local custom policy.
    // For an authored Sarkaz replacement, its sole verified ticket is the slot.
    let applies = if merchant.copper_extensions {
        !preferred.is_empty() && rng_chance(&mut rng, rules.preferred_ticket_chance)
    } else {
        preferred.len() == 1
    };
    let preferred_slot = applies
        .then(|| pool_index(&mut rng, &preferred, pool_config, PoolKind::ItemTicket)).flatten();
    if let Some(index) = preferred_slot {
        specs.push((preferred[index].clone(), rules.ticket_price));
    } else if zone==1 && merchant.initial_job_subset && (!merchant.dice_refresh || !high_roll) {
        let tickets: Vec<_> = rules.first_floor_jobs.iter()
            .map(|job| format!("{theme}_recruit_ticket_{job}")).filter(|id| available(id) && detail.dict_record("RecruitTickets", id).is_some()).collect();
        if let Some(index) = pool_index(&mut rng, &tickets, pool_config, PoolKind::ItemTicket) {
            specs.push((tickets[index].clone(), rules.ticket_price));
        }
    } else {
        take_shop_item(&draw, "ticket", rules.ticket_price, &mut rng, &mut specs, pool_config);
    }
    // 高点优先补两个稀有以上货位。若配置禁用了全部贵重候选，退回普通池。
    let premium = if high_roll {
        let ids: Vec<_> = relic_pool.iter().filter(|id| {
            detail.dict_record("Items", id).and_then(|row| row.i64("Rarity")).is_some_and(|r| r >= rules.premium_min_rarity)
        }).cloned().collect();
        pool_pick_indices(&mut rng, &ids, rules.premium_slots, pool_config, PoolKind::ItemRelic)
            .into_iter().map(|i| ids[i].clone()).collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let slots = if tiered { &rules.rogue_4_slots } else { &rules.normal_slots };
    let mut premium = premium.into_iter();
    for (kind, price) in slots {
        if let Some(id) = (kind == "relic").then(|| premium.next()).flatten() {
            specs.push((id, rules.premium_price));
        } else {
            take_shop_item(&draw, kind, *price, &mut rng, &mut specs, pool_config);
        }
    }
    if merchant.individual_regions {
        take_shop_item(&draw, "relic", rules.rogue_3_extra_relic_price, &mut rng, &mut specs, pool_config);
    }
    // 深埋迷境有独立区域键，即使由初霜湖泽进入也出售维护装置。
    if merchant.individual_regions && (zone != 1 || investigation) {
        take_shop_item(&draw, "vision", rules.rogue_3_vision_price, &mut rng, &mut specs, pool_config);
    }
    if merchant.individual_regions && half && !investigation {
        take_shop_item(&draw, "totem", rules.rogue_3_totem_price, &mut rng, &mut specs, pool_config);
    }
    if let Some((id,price))=merchant.fragment_stock.and_then(|pick|pick(pkg,&mut rng)) {specs.push((id.to_owned(),price));}
    let extra_slots = super::trader::bank_stock_slots(pkg, detail, &has);
    let bonus_slots = if (merchant.individual_regions || tiered || merchant.copper_extensions) && !investigation {
        let learned = super::development::run_nodes(state,theme);
        native_growth::linked(pkg,theme,learned.as_ref(),&current["game"],Growth::ShopSlots,None).max(0) as usize
    } else { 0 };
    let rare_refresh = tiered && refresh_generation > 0 && research_shop_permit(current, "temp_update_4");
    let sale_refresh = tiered && refresh_generation > 0 && research_shop_permit(current, "temp_update_5");
    let target_goods=extra_slots+bonus_slots+if merchant.individual_regions {
        if investigation {rules.rogue_3_investigation_target} else if half {rules.rogue_3_reduced_price_target} else {
            rules.rogue_3_target[0]+rng_below(&mut rng,rules.rogue_3_target[1]-rules.rogue_3_target[0]+1)
        }
    } else if tiered {
        if id=="zone_1_shop" {rules.rogue_4_first_target} else {rules.rogue_4_target}
    } else {specs.len()};
    while specs.len() < target_goods {
        let count = specs.len();
        if let Some(fill)=merchant.graded_fill {
            fill(pkg,current,rules,&mut rng,&mut specs,&locked,rare_refresh,pool_config)?;
        } else {
            take_shop_item(&draw, "relic", rules.relic_price, &mut rng, &mut specs, pool_config);
        }
        if specs.len() == count {
            break;
        }
    }
    if let Some(supplement)=merchant.supplement {
        let copper_seed=shelf_roll("copper");
        supplement(ExtraStock{state,pkg,detail,current,node,rules,relic_pool:&relic_pool,pool_config,zone,copper_seed,refresh_generation,fixed_candle,discs},&mut specs,&locked,&mut rng);
    }
    let sale_slot = (sale_refresh && !half && !specs.is_empty()).then(|| rng_below(&mut rng, specs.len()));
    let mut goods: Vec<Value> = specs
        .iter()
        .enumerate()
        .map(|(index, (item_id, cost))| {
            let item_id = if item_id.contains("_recruit_ticket_") {
                super::battle_reward::recruit_ticket_variant(
                    pkg,
                    current,
                    theme,
                    item_id,
                    "shop",
                )
            } else {
                item_id.clone()
            };
            let base=if merchant.rarity_price && (item_id.contains("_relic_") || item_id.contains("_totem_")) {
                detail.dict_record("Items",&item_id).and_then(|row|row.i64("Rarity"))
                    .filter(|r|(2..=4).contains(r)).map_or(*cost,|r|rules.rarity_price_step*r)
            } else if merchant.double_ticket_price && item_id.contains("_recruit_ticket_double_") {
                rules.double_ticket_price
            } else if merchant.temporary_ticket==Some(item_id.as_str()) {rules.rogue_4_temp_ticket_price}
            else {*cost};
            let sale = sale_slot == Some(index);
            let ratio: f64 = if half { rules.sale_ratio } else { 1.0 };
            let price = if tiered {
                research_offer_price(pkg, detail, current, &item_id, base, half || sale)
            } else {
                (base as f64 * ratio).ceil() as i64
            };
            let display = price != base || half || sale;
            let retain = if sale || (half && !(merchant.individual_regions || tiered)) { json!(rules.sale_ratio) } else { json!(1) };
            json!({
                "index": index.to_string(),
                "itemId": content::effective_relic_id(pkg, current, &item_id),
                "count": 1,
                "priceId": gold_id,
                "priceCount": price,
                "origCost": base,
                "displayPriceChg": display,
                "_retainDiscount": retain,
            })
        })
        .collect();
    if let Some(present)=merchant.present_stock {present(pkg,detail,current,node,rules,&has,&mut goods,&mut rng);}
    // 首笔投资发生在解锁任何银行奖励之前，傀影首次开通另行判定。
    let mode = current["game"]["mode"].as_str();
    let open = !profile.bank.deferred_open && investment && mode!=Some("MONTH_TEAM")
        && (!profile.bank.normal_only || mode==Some("NORMAL"));
    let can_put = open && state.get_i64_or_zero(&["rlv2", "outer", theme, "bank", "current"])
        < super::trader::bank_capacity(detail)?;
    let can_withdraw = open && super::trader::has_bank_effect(pkg, detail, "UNLOCK_WITHDRAW", &has);
    let can_battle = !profile.bank.deferred_open && super::trader::has_bank_effect(pkg, detail, "UNLOCK_SHOP_BATTLE", &has);
    let refresh_count=(merchant.refresh_limit)(state,pkg,current,theme,investigation)?;
    let withdraw_method=if profile.bank.keyed_exchange {"exchange"} else {"fee_add"};
    let refresh_method=if merchant.dice_refresh {"dice"} else {"direct"};
    let mut bank = json!({
        "open": open,
        "canPut": can_put,
        "canWithdraw": can_withdraw,
        "withdraw": 0,
        "cost": if profile.bank.keyed_exchange { 0 } else { 1 },
    });
    if let Some(limit)=profile.bank.limit_override {
        bank["withdrawLimit"]=json!(limit(pkg,detail,current)?);
    }
    let mut shop = json!({
        "bank": bank,
        "id": id,
        "goods": goods,
        "canBattle": can_battle,
        "hasBoss": true,
        "refreshCnt": refresh_count,
        "showRefresh": refresh_count > 0,
        "withdrawMethod": withdraw_method,
        "refreshMethod": refresh_method,
        "_done": false,
    });
    if let Some(finish)=merchant.finish_stock {
        let invitation_seed=shelf_roll("invitation");
        finish(StockView{rules,state,pkg,detail,current,now,invitation_seed,half,refresh_count},&mut shop);
    }
    Ok(shop)
}

const ROGUE_2_DISCOUNT_RELIC: &str = "rogue_2_relic_grace_49";
const ROGUE_2_REFRESH_RELIC: &str = "rogue_2_relic_grace_68";

fn sync_rogue_2_gold_prices(pkg: &Package, current: &Value, goods: &mut [Value]) {
    let active = current["inventory"]["relic"].as_object().is_some_and(|relics| {
        relics.values().any(|relic| {
            relic["id"].as_str() == Some(ROGUE_2_DISCOUNT_RELIC)
                && relic["used"].as_bool() != Some(true)
        })
    });
    let multiplier: f64 = if active {
        relic_buffs(pkg, "rogue_2", ROGUE_2_DISCOUNT_RELIC)
            .into_iter().flatten()
            .filter(|buff| buff.key == "shop_discount" && buff.text("id").as_deref() == Some("rogue_2_gold"))
            .filter_map(|buff| buff.num("up"))
            .map(|up| (1.0 + up).max(0.0))
            .product()
    } else {
        1.0
    };
    for good in goods {
        if good["priceId"].as_str() != Some("rogue_2_gold") || good["count"].i64_or_zero() <= 0 {
            continue;
        }
        let Some(base) = good["origCost"].as_i64().filter(|&cost| cost > 0) else { continue };
        let Some(retained) = good["_retainDiscount"].as_f64().filter(|ratio| ratio.is_finite() && *ratio > 0.0) else { continue };
        // 保留骰子折扣，按原价重新计算，购买铁锤或重复打开商店时不会被再次乘算。
        let ratio = retained * multiplier;
        PublishedPrice::post(good, ((base as f64 * ratio).ceil() as i64).max(1), retained != 1.0);
    }
}

// 低点只换两个货位，保留其余商品的售罄状态和原折扣。
pub(super) fn apply_rogue_2_roll(
    state: &mut PlayerState, pkg: &Package, current: &Value, previous: &Value,
    rebuilt: &mut Value, result: DiceShelf, draw:u64,
) {
    let Ok(rules) = local_shelf(pkg) else { return };
    let Some(goods) = rebuilt["goods"].as_array_mut() else { return };
    let mut rng = SeededRng::new(draw);
    let mut changed: Vec<_> = (0..goods.len()).collect();
    if let DiceShelf::Partial(changed_count) = result {
        let Some(old) = previous["goods"].as_array() else { return };
        let mut merged = old.clone();
        // 招募券变体转换后仍可能与旧货架重复。候选与货位分别抽取，避免短货架漏换。
        let mut slots: Vec<_> = (0..old.len()).collect();
        let mut picked = Vec::new();
        while picked.len() < changed_count && !changed.is_empty() && !slots.is_empty() {
            let i = changed.swap_remove(rng_below(&mut rng, changed.len()));
            if old.iter().chain(&merged).any(|good| good["itemId"] == goods[i]["itemId"]) {
                continue;
            }
            let slot = slots.swap_remove(rng_below(&mut rng, slots.len()));
            goods[i]["_retainDiscount"] = old[slot]["_retainDiscount"].clone();
            goods[i]["index"] = old[slot]["index"].clone();
            merged[slot] = goods[i].take();
            picked.push(slot);
        }
        *goods = merged;
        changed = picked;
    }
    let unlocked = super::rogue_2_progress::run_development(state);
    let percent = native_growth::amount(pkg, "rogue_2", unlocked.as_ref(), Growth::MerchantRollPrice, None);
    let discount = (percent > 0).then_some(percent as f64 / 100.0);
    let mut offers = Vec::new();
    if result == DiceShelf::Premium {
        let mut candidates: Vec<_> = changed.iter().copied().filter(|&i| {
            goods[i]["origCost"].i64_or_zero() >= rules.premium_price
                && goods[i]["itemId"].as_str().is_some_and(|id| id.starts_with("rogue_2_relic_"))
        }).collect();
        for _ in 0..rules.premium_slots.min(candidates.len()) {
            offers.push(candidates.swap_remove(rng_below(&mut rng, candidates.len())));
        }
    }
    for i in changed {
        let ratio = if offers.contains(&i) {
            discount.unwrap_or(rules.rogue_2_base_roll_rate)
        } else if let Some(rate) = discount.filter(|_| super::buffs::View::new("rogue_2")
            .with_package(pkg).with_current(current).amount("shop", "rogue_2.extraDiscountChance")
            .is_some_and(|p| rng_chance(&mut rng, p))) {
            rate
        } else {
            continue;
        };
        let retained = goods[i]["_retainDiscount"].as_f64().unwrap_or(1.0);
        goods[i]["_retainDiscount"] = json!(retained * ratio);
    }
    sync_rogue_2_gold_prices(pkg, current, goods);
}

pub(super) fn offer_rogue_2_refresh_relic(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    shop: &mut Value,
    result: DiceShelf,
    draw:u64,
    pool_config: Option<&RunPoolConfig>,
) {
    let Ok(rules) = local_shelf(pkg) else { return };
    if result != DiceShelf::Premium || roguelike_item_type(pkg, detail, ROGUE_2_REFRESH_RELIC).as_deref() != Some("RELIC")
        || has_relic(current, ROGUE_2_REFRESH_RELIC)
        || pool_config.and_then(|config| config.weight(PoolKind::ItemRelic, ROGUE_2_REFRESH_RELIC)) == Some(0)
    {
        return;
    }
    let Some(goods) = shop["goods"].as_array_mut() else { return };
    if goods.iter().any(|good| good["itemId"].as_str() == Some(ROGUE_2_REFRESH_RELIC)) {
        return;
    }
    // PRTS 已确认骰点门槛，缺少官服出现率和货位样本。
    let mut rng = SeededRng::new(draw);
    if !rng_chance(&mut rng, rules.rogue_2_refresh_relic_chance) {
        return;
    }
    let offer = goods.iter_mut().filter(|good| {
        good["itemId"].as_str().is_some_and(|id| {
            roguelike_item_type(pkg, detail, id).as_deref() == Some("RELIC")
        })
    }).min_by_key(|good| good["origCost"].i64_or_zero());
    if let Some(offer) = offer {
        offer["itemId"] = json!(ROGUE_2_REFRESH_RELIC);
        offer["origCost"] = json!(rules.premium_price);
        sync_rogue_2_gold_prices(pkg, current, goods);
    }
}

pub(super) fn shop_gold_id(detail: &Record<'_>, _theme: &str) -> String {
    NativeResource::Gold.id(detail).map(str::to_owned).unwrap_or_default()
}

pub(super) fn is_rogue_6_merchant(node_type: i64) -> bool {
    matches!(node_type, EV_SHOP | EV_BATTLE_SHOP | ROGUE_6_SCRAP_SHOP)
}

const ROGUE_3_HAMMER: &str = "rogue_3_relic_legacy_58";

// 只在生成货架、当场购入铁锤时调用一次，保留坍缩和密文的价格效果。
fn apply_rogue_3_hammer(pkg: &Package, detail: &Record<'_>, current: &Value, goods: &mut [Value]) {
    if !has_relic(current, ROGUE_3_HAMMER) {
        return;
    }
    let effects = relic_buffs(pkg, "rogue_3", ROGUE_3_HAMMER).unwrap_or_default();
    for good in goods {
        if good["priceId"] != "rogue_3_gold" || good["count"].i64_or_zero() <= 0 {
            continue;
        }
        let Some(price) = good["priceCount"].as_i64().filter(|n| *n > 0) else { continue };
        let Some(rarity) = good["itemId"].as_str()
            .and_then(|id| detail.dict_record("Items", id))
            .and_then(|row| row.i64("Rarity"))
            .and_then(|value| pkg.enum_name("enum__Torappu_RoguelikeGameItemRarity", value))
        else { continue };
        if let Some(up) = effects.iter().find(|buff| {
            buff.key == "shop_discount_rarity" && buff.text("id").as_deref() == Some("rogue_3_gold")
                && buff.text("rarity").as_deref() == Some(rarity)
        }).and_then(|buff| buff.num("up")) {
            let discounted = ((1.0 + up) * price as f64).ceil() as i64;
            let marked=up!=0.0 || good["displayPriceChg"]==true;
            PublishedPrice::post(good,discounted.max(1),marked);
        }
    }
}

/// Resolve a declared source slot, never infer slots from saved goods or price.
fn band_shop_tickets(
    pkg: &Package, current: &Value, detail: &Record<'_>, theme: &str, source_slot: &str,
    priced_temporary_ticket: Option<&str>, legacy_profession_preference: bool,
) -> Vec<String> {
    let mut tickets = std::collections::BTreeSet::new();
    for (slot, buffs) in content::active_relic_buffs(pkg, current, theme) {
        let mut destinations = buffs.iter()
            .filter(|buff| buff.key == "change_shop_slot_pool")
            .filter_map(|buff| {
                let mapping = buff.text("mapping")?;
                let (source, destination) = mapping.split_once(':')?;
                (source == source_slot).then(|| destination.to_owned())
            });
        let Some(destination) = destinations.next() else { continue };
        if destinations.any(|target| target != destination) { continue; }
        if destination == "pool_recruit_temp_01" {
            // Membership is shown by this same band's declared startup ticket
            // and its purchase text. Only a theme already quoting it may post it.
            if let Some(id) = priced_temporary_ticket.filter(|id| {
                let supported = detail.dict_record("RecruitTickets", id).is_some()
                    && roguelike_item_type(pkg, detail, id).as_deref() == Some("RECRUIT_TICKET")
                    && buffs.iter().any(|buff| buff.key == "initial_recruit_reward"
                        && buff.text("id").as_deref() == Some(*id) && buff.num("count") == Some(1.0));
                if !supported { return false; }
                let Some(name) = detail.dict_record("Items", id)
                    .and_then(|item| item.nonempty_str("Name")) else { return false };
                current["inventory"]["relic"][slot].field_str("id")
                    .and_then(|band| detail.dict_record("Items", band))
                    .and_then(|item| item.str("Usage"))
                    .is_some_and(|usage| usage.contains(&format!("可以购买到{name}")))
            }) {
                tickets.insert(id.to_owned());
            }
            continue;
        }
        let Some(group) = destination.strip_prefix("pool_recruit_double_")
            .filter(|group| !group.is_empty() && group.bytes().all(|c| c.is_ascii_digit()))
        else { continue };
        let ticket = format!("{theme}_recruit_ticket_double_{group}");
        if detail.dict_record("RecruitTickets", &ticket)
            .and_then(|ticket| ticket.list("ProfessionList")).is_some_and(|jobs| jobs.len() == 2)
            && roguelike_item_type(pkg, detail, &ticket).as_deref() == Some("RECRUIT_TICKET")
        {
            tickets.insert(ticket);
        } else if legacy_profession_preference {
            // The four missing doubles were previously represented as a local
            // profession preference in Jieyuan only, not as native double pools.
            for jobs in buffs.iter().filter(|buff| buff.key == "recruit_cost")
                .filter_map(|buff| buff.text("profession"))
            {
                for job in jobs.split(',') {
                    let ticket = format!("{theme}_recruit_ticket_{}", job.trim().to_ascii_lowercase());
                    if detail.dict_record("RecruitTickets", &ticket).is_some() {
                        tickets.insert(ticket);
                    }
                }
            }
        }
    }
    tickets.into_iter().collect()
}

fn configure_rogue_3_shop(
    rules: &ShelfRules,
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    shop: &mut Value,
    now: i64,
    invitation_seed:u64, half:bool,
) {
    let goods = some_or!(shop["goods"].as_array_mut(), return);
    let mut rng = SeededRng::new(invitation_seed);
    if super::rogue_3_chaos::invite_available(state, detail, current, now)
        && rng_chance(&mut rng, rules.rogue_3_invitation_chance)
    {
        if let Some(good) = goods.iter_mut().rev().find(|good| {
            good["itemId"].as_str().is_some_and(|id| id.starts_with("rogue_3_relic_"))
        }) {
            good["itemId"] = json!("rogue_3_relic_boss_4a");
            good["origCost"] = json!(rules.rogue_3_invitation_price);
            good["priceCount"] = json!(rules.rogue_3_invitation_price);
            good["displayPriceChg"] = json!(half);
        }
    }
    for good in goods {
        let base = some_or!(good["origCost"].as_i64(), continue);
        let previous = good["priceCount"].as_i64().unwrap_or(base);
        let price = super::rogue_3_chaos::shop_price(current, base, previous);
        let marked=good["displayPriceChg"]==true || price!=base;
        PublishedPrice::post(good,price,marked);
    }
}

fn rogue_6_can_recycle(state: &mut PlayerState, pkg: &Package, node_type: i64) -> bool {
    node_type == ROGUE_6_SCRAP_SHOP
        || (is_rogue_6_merchant(node_type) && native_growth::run(state, pkg, "rogue_6", Growth::SellScrap) > 0)
}

fn rogue_6_relic_available(detail: &Record<'_>, current: &Value, id: &str) -> bool {
    let base = relics::base_id(id);
    if base == relics::EXHAUSTED_POOL_RELIC {
        return relics::exhausted_pool_relic(detail, current).is_some();
    }
    !relics::instances(current)
        .any(|(_, item)| item["id"].as_str().map(relics::base_id) == Some(base))
}

fn rogue_6_loot_good(good: &Value) -> bool {
    good["_retainDiscount"].as_f64() == Some(0.0) && good["priceCount"].as_i64() == Some(0)
}

fn rogue_6_gold_quote(pkg: &Package, detail: &Record<'_>, current: &Value, good: &Value) -> Option<(i64, i64)> {
    let id = good["itemId"].as_str()?;
    // A previously materialized quote may be consumed as such; SellPrice
    // describes the scrap's resale value, never the merchant's asking price.
    let base = good["origCost"].as_i64().filter(|cost| *cost >= 0)?;
    let price = if rogue_6_loot_good(good) {
        0 // 商店战清零的货架；开打至领奖结束仍由 pending 门禁保护。
    } else {
        let fixed = good["_retainDiscount"].as_f64().filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(1.0);
        relics::shop_price(pkg, detail, current, id, (base as f64 * fixed).ceil() as i64)
    };
    Some((base, price))
}

fn grid_quotes(pkg: &Package, detail: &Record<'_>, current: &Value, shop: &Value)
    -> std::collections::BTreeMap<(String, String), (i64, i64)> {
    let gold = shop_gold_id(detail, "rogue_6");
    shop["goods"].array_items().filter(|g| g["count"].i64_or_zero() > 0 && g["priceId"] == gold && !rogue_6_loot_good(g))
        .filter_map(|g| Some(((slot_identity(g)?.into_owned(),g["itemId"].as_str()?.to_owned()), rogue_6_gold_quote(pkg,detail,current,g)?)))
        .collect()
}

pub(super) fn sync_rogue_6_merchant_shelf(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    shop: &mut Value,
) {
    let gold = shop_gold_id(detail, "rogue_6");
    let Some(goods) = shop["goods"].as_array_mut() else { return };
    for good in goods {
        if good["count"].i64_or_zero() <= 0 || good["priceId"].as_str() != Some(&gold) {
            continue;
        }
        // 缺基础报价不能更新折扣，也不能擅自删除已有货物。
        if let Some((base, price)) = rogue_6_gold_quote(pkg, detail, current, good) {
            if !rogue_6_loot_good(good) {
                let fixed = good["_retainDiscount"].as_f64().is_some_and(|v| v != 1.0);
                PublishedPrice::post(good, price, fixed || base != price);
            }
        }
    }
}

/// 既有货架可沿用，原包的回收价不能代作新货架的进货表和购买价。
pub(super) fn require_rogue_6_merchant_stock(node_type: i64) -> RuleResult {
    if is_rogue_6_merchant(node_type) {
        return Err(RuleError::bad_request("当前原包没有行商进货表和购买标价，不能新建或刷新货架；不会覆盖已有货架"));
    }
    Ok(())
}

/// 客户端用 recycleGoods[].index 反查 scrap.inventory；回收报价是实例当前估价，
/// 不能从物品 ID 合并，也不能用内容包的初始估价覆盖已经变化的 value。
pub(super) fn sync_rogue_6_scrap_recycle(pkg: &Package, shop: &mut Value, current: &Value, detail: &Record<'_>) {
    if !shop.get("recycleGoods").is_some_and(Value::is_array) {
        return;
    }
    let gold_id = shop_gold_id(detail, "rogue_6");
    let mut recycle = Vec::new();
    if let Some(inventory) = current["module"]["scrap"]["inventory"].as_object()
    {
        for (inst_id, scrap) in inventory {
            let item_id = some_or!(scrap.field_str("id"), continue);
            let value = some_or!(scrap.field_i64("value"), continue);
            let price = super::rogue_6_mechanics::scrap_sale_value(pkg, current, value);
            recycle.push(json!({
                "index": inst_id,
                "itemId": item_id,
                "count": 1,
                "priceId": gold_id,
                "priceCount": price,
                "origCost": price,
                "displayPriceChg": false,
                "ban": 0,
            }));
        }
    }
    shop["recycleCount"] = json!(recycle.len());
    shop["recycleGoods"] = Value::Array(recycle);
}

pub(super) fn find_shop_event(pending: &[Value]) -> Option<usize> {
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
pub(super) fn pending_has_battle(pending: &[Value]) -> bool {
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

pub(super) fn shop_content(event: &Value) -> Option<Value> {
    let key = shop_content_key(event)?;
    event
        .get("content")
        .and_then(|content| content.get(key))
        .cloned()
}

pub(super) struct ShopVisit {pub(super) id:EventId,pub(super) shelf:Value,battle:bool}
impl ShopVisit {
    fn published_refresh(shelf: &Value) -> Option<i64> {
        (shelf["refreshCnt"].as_i64()? > 0).then_some(())?;
        shelf["refreshCost"].as_i64().filter(|price| *price >= 0)
    }

    pub(super) fn front(player:&Value)->RuleResult<Option<Self>> {
        let pending=PendingQueue::view(player);
        if pending_has_battle(pending) || find_shop_event(pending)!=Some(0) {return Ok(None);}
        let event=&pending[0];
        let id=EventId::read(event)?;
        RuleError::reject_if(pending.iter().filter(|other|other["index"].as_str()==Some(id.as_str())).count()!=1,"商店事件缺少唯一 index")?;
        let shelf=shop_content(event).or_bad_request("商店事件内容缺失")?;
        Ok(Some(Self{id,shelf,battle:event["type"]=="BATTLE_SHOP"}))
    }
}

pub(in crate::rlv2) fn save_visit_shelf(pending:&mut PendingQueue,id:&EventId,shelf:Value)->RuleResult {
    let key=pending.as_slice().iter().find(|e| e["index"].as_str()==Some(id.as_str())).and_then(shop_content_key)
        .or_internal("原商店事件不存在")?;
    RuleError::internal_if(!pending.update(id,|content|content[key]=shelf),"原商店内容不存在")
}

/// A slot is not an item or array position. Named slots and old numeric wire
/// values are accepted only when the current shelf identifies a unique offer.
fn slot_identity(good: &Value) -> Option<std::borrow::Cow<'_, str>> {
    match &good["index"] {
        Value::String(key) => Some(std::borrow::Cow::Borrowed(key.as_str())),
        Value::Number(n) => Some(std::borrow::Cow::Owned(n.as_u64()?.to_string())),
        _ => None,
    }
}

fn good_position(goods: &[Value], select: &str) -> Option<usize> {
    if select.is_empty() {return None;}
    let mut matches = goods.iter().enumerate().filter(|(_,good)| slot_identity(good).as_deref() == Some(select));
    let (slot,_) = matches.next()?;
    matches.next().is_none().then_some(slot)
}

struct ShelfCharge {
    quote: ResourceQuote,
    counters: Option<SpendKind>,
    amount: i64,
}

impl ShelfCharge {
    fn record(&self,state:&mut PlayerState,player:&mut Value,theme:&str) {
        if self.amount == 0 { return; }
        if let Some(kind)=&self.counters {record_shop_payment(state,player,theme,kind,self.amount);}
    }
}

fn shelf_quote(detail:&Record<'_>,_theme:&str,id:&str,amount:i64)->RuleResult<ShelfCharge> {
    RuleError::reject_if(amount<0 || (amount>0 && id.is_empty()),"货位报价缺失或无效")?;
    if amount==0 {
        return Ok(ShelfCharge{quote:ResourceQuote::default(),counters:None,amount});
    }
    let kind=if NativeResource::Gold.id(detail)==Some(id) {
        SpendKind::Gold
    } else if NativeResource::Hp.id(detail)==Some(id) {
        SpendKind::Hp{keep_one:true}
    } else if NativeResource::Shield.id(detail)==Some(id) {
        SpendKind::Shield
    } else {
        SpendKind::Consumable(id.to_owned())
    };
    Ok(ShelfCharge{quote:ResourceQuote::single(kind.clone(),amount)?,counters:Some(kind),amount})
}

fn pay_shop_price(
    state: &mut PlayerState, player: &mut Value, current: &mut Value,
    detail: &Record<'_>, theme: &str, id: &str, amount: i64,
) -> bool {
    let Ok(charge)=shelf_quote(detail,theme,id,amount) else { return false };
    if charge.quote.pay_parts(player,current).is_err() { return false; }
    charge.record(state,player,theme);
    true
}

fn buy_shop_good(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    theme: &str,
    detail: &Record<'_>,
    now: i64,
    player: &mut Value,
    current: &mut Value,
    shop: &mut Value,
    select: &str,
    sky_shop: bool,
    event_index: &str,
    ticket_indexes: &mut Vec<String>,
    pushes: &mut Vec<Value>,
) -> RuleResult<bool> {
    let half = shop["id"] == "zone_6_shop";
    let goods = some_or!(shop.get_mut("goods").and_then(Value::as_array_mut), return Ok(false));
    let position = good_position(goods, select);
    let position = some_or!(position, return Ok(false));
    let good = &goods[position];
    let count = good.field_i64("count").unwrap_or(0);
    if count <= 0 {
        return Ok(false);
    }
    let item_id = good.field_str("itemId")
        .unwrap_or_default()
        .to_string();
    let price_id = good.field_str("priceId")
        .unwrap_or_default()
        .to_string();
    if item_id.is_empty() {
        return Ok(false);
    }
    let Some(kind)=roguelike_item_type(pkg,detail,&item_id).filter(|kind|kind!="NONE") else { return Ok(false); };
    if matches!(kind.as_str(), "RELIC" | "LEGACY")
        && content::resolve_relic_family(pkg, current, &item_id).is_some()
        && content::has_relic_family(pkg, current, &item_id)
    {
        return Ok(false);
    }
    let merchant=policy::require(theme)?.shop;
    let Some(price_count)=(merchant.quote_offer)(pkg,detail,current,good,theme,&kind,half)? else {return Ok(false)};
    let charge=shelf_quote(detail,theme,&price_id,price_count)?;
    if !charge.quote.can_pay_parts(player,current) { return Ok(false); }
    let is_ticket=kind=="RECRUIT_TICKET" || kind=="UPGRADE_TICKET"
        || (kind=="CUSTOM_TICKET" && recruit::custom_ticket_effect(pkg, detail, &item_id)==Some(recruit::TicketEffect::Candle));
    let source_grant=is_ticket || kind=="EXPLORE_TOOL";
    let grants = if source_grant { Vec::new() } else {
        vec![json!({"id":item_id,"type":"ITEM","count":1})]
    };
    let plan=TradePlan::new(charge.quote.clone(),grants);
    let reward=RunRewards::new(pkg,theme,detail,now).from_source(super::economy::RewardSource::Shop);
    let gold_before = player["property"]["gold"].i64_or_zero();
    pushes.extend(plan.commit_with(&reward,state,player,current,|state,player,current|{
        charge.record(state,player,theme);
        if matches!(theme, "rogue_2" | "rogue_3") && matches!(charge.counters.as_ref(), Some(SpendKind::Gold)) {
            let gold_paid = gold_before.saturating_sub(player["property"]["gold"].i64_or_zero());
            super::monthly::note_gold_spent(state, pkg, &current["game"], gold_paid)?;
        }
        if let Some(bonus)=merchant.trade_bonus {bonus(state,pkg,detail,current,player,now)?;}
        if is_ticket {
            // Keep the shop's deferred ticket source and activation/receipt.
            let index=add_recruit_ticket_entry(current,&item_id,now,super::recruit::TicketSource::Shop)?;
            ticket_indexes.push(index);
        } else if kind=="EXPLORE_TOOL" {
            add_explore_tool(current,&item_id,1,now);
            count_exploration_item(state,theme,1);
            super::settle::record_scored_items(state,1)?;
        }
        Ok(Vec::new())
    })?);
    super::ending_details::note_purchase(state, pkg, current, &item_id, 1, &price_id, price_count)?;
    if let Some(good)=goods.get_mut(position) { good["count"]=json!(count-1); }
    if !source_grant && !sky_shop && merchant.portal_item==Some(item_id.as_str()) {
        crate::ext::ext_set(state,&["rlv2","run","whistleShop"],json!(event_index))?;
    }
    if let Some(reprice)=merchant.reprice { reprice(pkg,detail,current,goods,&item_id,half); }
    Ok(true)
}

fn research_offer_price(
    pkg: &Package, detail: &Record<'_>, current: &Value, id: &str, base: i64, half: bool,
) -> i64 {
    let ratio = if half { 0.5 } else { 1.0 };
    (base as f64 * ratio * super::rogue_4_era::shop_multiplier(current)
        * super::rogue_4_relics::shop_multiplier(pkg, detail, current, id)).ceil() as i64
}

fn hire_shop_good(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    player: &mut Value,
    current: &mut Value,
    shop: &mut Value,
    select: &str,
) -> RuleResult<bool> {
    let remaining = shop["buyLimit"].i64_or_zero();
    if remaining <= 0 {
        return Ok(false);
    }
    let goods = some_or!(shop["goods"].as_array_mut(), return Ok(false));
    let position = some_or!(good_position(goods, select), return Ok(false));
    let good = &mut goods[position];
    let id = some_or!(good["itemId"].as_str(), return Ok(false));
    let cost = some_or!(good["priceCount"].as_i64().filter(|cost| *cost >= 0), return Ok(false));
    let gold = shop_gold_id(detail, "rogue_6");
    if good["count"].as_i64() != Some(1)
        || good["priceId"].as_str() != Some(&gold)
        || super::mercenary::in_troop(current, id, false)
    {
        return Ok(false);
    }
    let chars = current["troop"]["chars"].as_object().or_internal("对局编队缺失")?;
    let inst = super::recruit::next_troop_inst(state, chars)?;
    let mut character = super::mercenary::character(pkg, id, inst).or_internal("佣兵养成数据缺失")?;
    if !pay_shop_price(state, player, current, detail, "rogue_6", &gold, cost) {
        return Ok(false);
    }
    super::training_effects::project_char(state, "rogue_6", id, &mut character);
    current["troop"]["chars"][inst.to_string()] = character;
    super::ending_details::note_purchase(state, pkg, current, id, 1, &gold, cost)?;
    good["count"] = json!(0);
    run_counter_add(state, &["hiredChars"], 1);
    shop["buyLimit"] = json!(remaining - 1);
    Ok(true)
}

fn research_shop_permit(current: &Value, id: &str) -> bool {
    current["game"]["mode"].as_str() == Some("NORMAL")
        && super::rogue_4_upgrade::unlocked(current, "BATTLE_SHOP", id)
}

fn rogue_4_recycle_price(weight: i64) -> i64 {
    if weight >= 4 { 2 } else { 1 }
}

fn sync_rogue_4_recycle(shop: &mut Value, current: &Value, detail: &Record<'_>) {
    let enabled = research_shop_permit(current, "node_update_7");
    let remaining = shop["recycleCount"].i64_or_zero().clamp(0, 5);
    let remaining = if enabled { remaining } else { 0 };
    shop["recycleCount"] = json!(remaining);

    let gold = shop_gold_id(detail, super::rogue_4_mechanics::THEME);
    let mut slots: Vec<_> = current["module"]["fragment"]["fragments"].as_object()
        .into_iter()
        .flatten()
        .filter(|(_, fragment)| fragment["used"].as_bool() != Some(true))
        .filter_map(|(index, fragment)| {
            Some((index, fragment["id"].as_str()?, fragment["weight"].as_i64()?))
        })
        .collect();
    slots.sort_by_key(|(index, _, _)| index.strip_prefix("f_").and_then(|n| n.parse::<u64>().ok()));
    let goods = if remaining > 0 {
        slots.into_iter().map(|(index, id, weight)| {
            let price = rogue_4_recycle_price(weight);
            json!({
                "index": index,
                "itemId": id,
                "priceId": gold,
                "priceCount": price,
                "origCost": price,
                "displayPriceChg": false,
                "count": 1,
            })
        }).collect()
    } else {
        Vec::new()
    };
    shop["recycleGoods"] = Value::Array(goods);
}

fn recycle_rogue_4_fragment(
    current: &mut Value,
    player: &mut Value,
    shop: &mut Value,
    index: &str,
) -> RuleResult {
    let remaining = shop["recycleCount"].i64_or_zero().clamp(0, 5);
    RuleError::reject_if(remaining == 0 || !research_shop_permit(current, "node_update_7"), "本商店当前不能回购思绪")?;
    let fragment = current
        .pointer_mut("/module/fragment/fragments")
        .and_then(Value::as_object_mut)
        .and_then(|fragments| fragments.get_mut(index))
        .filter(|fragment| fragment["used"].as_bool() != Some(true))
        .or_bad_request("没有这缕可回购的思绪")?;
    let weight = fragment["weight"].as_i64().or_bad_request("思绪负荷缺失")?;
    let gold = player["property"]["gold"].as_i64().or_bad_request("源石锭余额缺失")?;

    player["property"]["gold"] = json!(gold.saturating_add(rogue_4_recycle_price(weight)));
    fragment["used"] = json!(true);
    super::rogue_4_mechanics::update_weight(current);
    shop["recycleCount"] = json!(remaining - 1);
    Ok(())
}

fn recycle_rogue_6_scrap(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    shop: &mut Value,
    inst_id: &str,
    now: i64,
    event_index: &str,
    pushes: &mut Vec<Value>,
) -> RuleResult<bool> {
    let listed = shop.field_array("recycleGoods")
        .is_some_and(|goods| {
            goods.iter().any(|good| {
                good.field_str("index") == Some(inst_id)
                    && good.field_i64("count") == Some(1)
            })
        });
    let owned = current
        .pointer("/module/scrap/inventory")
        .is_some_and(|inventory| inventory.get(inst_id).is_some());
    if !listed || !owned {
        return Ok(false);
    }
    let free_refresh = scrap::sale_refreshes_shop(current, inst_id);
    pushes.extend(scrap::sell(state, pkg, current, player, inst_id, now)?);
    if free_refresh {
        let detail = pkg.rogue_detail("rogue_6").or_internal("黑流树海主题缺失")?;
        let seq = event_index
            .strip_prefix("e_").and_then(|s| s.parse().ok()).or_internal("商店事件缺少 index")?;
        refresh_rogue_6_shelf(state, pkg, current, &detail, shop, now, seq)?;
    }
    Ok(true)
}

pub(super) fn rebuild_shop_for_event(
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

/// 2.7.91 将 2.7.71 的 shopAction 拆为 buyGoods 和 leaveShop。
pub fn shop_action(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    buy: &[String],
    recycle: &[String],
    leave: bool,
) -> RuleResult<bool> {
    shop_action_with_pushes(state, pkg, now, buy, recycle, leave).map(|(changed, _)| changed)
}

pub fn shop_action_with_pushes(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    buy: &[String],
    recycle: &[String],
    leave: bool,
) -> RuleResult<(bool, Vec<Value>)> {
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).decide(|candidate, pkg, now| {
        let outcome=apply_shop_action(candidate,pkg,now,buy,recycle,leave)?;
        if !outcome.0 { return Ok(Decision::Unchanged(outcome)); }
        super::runtime::profile::refresh_trade_missions(candidate,pkg)?;
        Ok(Decision::Commit(outcome))
    })
}

fn apply_shop_action(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    buy: &[String],
    recycle: &[String],
    leave: bool,
) -> RuleResult<(bool, Vec<Value>)> {
    let theme=common::require_theme(state)?;
    let merchant=policy::require(&theme)?.shop;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    let mut player = common::player_from_current(&current)?;
    let Some(visit)=ShopVisit::front(&player)? else {return Ok((false,Vec::new()));};
    let venue_type=if merchant.grid_merchant {
        let node_type = cursor_node(&current)
            .and_then(|cursor| cursor.node["type"].as_i64())
            .unwrap_or(0);
        if !(is_rogue_6_merchant(node_type) || node_type == super::mercenary::NODE
            || (node_type == super::event_kind::EMPTY_GLADE && visit.battle))
        {
            return Ok((false, Vec::new()));
        }
        node_type
    } else {
        0
    };
    let event_index=visit.id.as_str().to_owned();
    let mut shop=visit.shelf;
    let employ = venue_type == super::mercenary::NODE;
    let loot = venue_type == super::event_kind::EMPTY_GLADE;
    let closed = matches!(venue_type, EV_SHOP | EV_BATTLE_SHOP) && shop["hasBoss"] == false;
    if (loot && shop["hasBoss"] != false)
        || (closed && (!leave || !buy.is_empty() || !recycle.is_empty()))
    {
        return Ok((false, Vec::new()));
    }
    let sky_shop=merchant.sky_visit(&current);
    let grid = merchant.grid_merchant && !employ && !loot && !closed;
    let grid_quotes_before = grid.then(|| grid_quotes(pkg, &detail, &current, &shop));

    let inventory_before = current.get("inventory").cloned();
    let buff_before = current.get("buff").cloned();
    let module_before = current.get("module").cloned();
    let troop_before = current.get("troop").cloned();
    let map_before = current.get("map").cloned();
    let mut bought = 0;
    let mut sold = 0;
    let mut ticket_indexes = Vec::new();
    let mut pushes = Vec::new();
    for select in buy {
        let purchased = if employ {
            hire_shop_good(state, pkg, &detail, &mut player, &mut current, &mut shop, select)?
        } else {
            buy_shop_good(
                state,
                pkg,
                &theme,
                &detail,
                now,
                &mut player,
                &mut current,
                &mut shop,
                select,
                sky_shop,
                &event_index,
                &mut ticket_indexes,
                &mut pushes,
            )?
        };
        if purchased {
            bought += 1;
            if let Some(receipt)=merchant.loyalty_purchase {
                receipt(
                    state, pkg, &detail, &mut current, &mut player, &mut shop, &event_index, now,
                )?;
            }
        } else {
            return Err(RuleError::bad_request("当前无法购买所选商品；整笔交易未生效"));
        }
    }
    let can_recycle = !merchant.grid_merchant || rogue_6_can_recycle(state, pkg, venue_type);
    RuleError::reject_if(!can_recycle && !recycle.is_empty(),"本次到访不提供回购；整笔交易未生效")?;
    for recycle_index in recycle {
        let recycled = if merchant.grid_merchant {
            recycle_rogue_6_scrap(
                state,
                pkg,
                &mut current,
                &mut player,
                &mut shop,
                recycle_index,
                now,
                &event_index,
                &mut pushes,
            )?
        } else if merchant.graded_collection {
            recycle_rogue_4_fragment(&mut current, &mut player, &mut shop, recycle_index)?;
            true
        } else {
            false
        };
        RuleError::reject_if(!recycled,"所选回收物不是当前可回收的实例；整笔交易未生效")?;
        sold += 1;
    }
    if bought == 0 && sold == 0 && (!leave || !buy.is_empty() || !recycle.is_empty()) {
        return Ok((false, Vec::new()));
    }
    if merchant.graded_collection {
        sync_rogue_4_recycle(&mut shop, &current, &detail);
    }
    // 先完成商品附带的招募，再从商店推进地图。
    let leave = leave && bought == buy.len() as i64 && sold == recycle.len() as i64
        && ticket_indexes.is_empty()
        && player["pending"].as_array().is_some_and(|events| find_shop_event(events) == Some(0));
    if let Some(previous) = grid_quotes_before {
        let after = grid_quotes(pkg, &detail, &current, &shop);
        if let Some(goods) = shop["goods"].as_array_mut() {
            for good in goods {
                let Some(slot) = slot_identity(good) else { continue; };
                let key = (slot.into_owned(), good["itemId"].str_or_empty().to_owned());
                if let (Some(&(base, old)), Some(&(_, next))) = (previous.get(&key), after.get(&key)) {
                    // An unrelated purchase, an unmodelled fixed discount, or a newly restocked slot cannot reprice an existing quote.
                    if old != next && PublishedPrice::amount(good) == Some(old) {
                        let fixed = good["_retainDiscount"].as_f64().is_some_and(|v| v != 1.0);
                        PublishedPrice::post(good, next, fixed || next != base);
                    }
                }
            }
        }
        if can_recycle {
            sync_rogue_6_scrap_recycle(pkg, &mut shop, &current, &detail);
        }
    }

    if merchant.grid_merchant && !loot && !closed {
        if let Some(CursorNode { zone_key: zone, index: node, .. }) = cursor_node(&current) {
            project_rogue_6_shelf(&mut current, &zone, &node, &shop);
            if leave {
                crate::ext::ext_set(
                    state,
                    &["rlv2", "run", "scrapShops", &zone, &node],
                    shop.clone(),
                )?;
            }
        }
    }
    if let Some(venue)=merchant.regional_market {
        // 打劫后坎诺特已经离场，拾取剩余商品不能重新开启普通商店。
        if bought > 0 && (sky_shop || shop["hasBoss"] == true) {
            (venue.on_purchase)(&current,&mut shop);
        }
        if let Some(CursorNode { zone_key: zone, index: node, .. }) = cursor_node(&current) {
            if (venue.is_here)(&current,&zone,&node) {
                (venue.save)(state,&zone,&node,&shop)?;
                (venue.project)(&mut current,&zone,&node,&shop);
            }
        }
    }
    // 收藏品入手效果可能在 player.pending 前插招募，结账时不能用旧队列覆盖。
    let mut pending=PendingQueue::from_player(&player);
    save_visit_shelf(&mut pending,&visit.id,shop)?;
    if leave {
        if let Some(close)=merchant.close_visit {close(state,&mut current,&event_index)?;}
        pending.consume(&event_index).or_internal("离店事件不存在")?;
    }
    player["state"]=json!(if pending.is_empty() { "WAIT_MOVE" } else { "PENDING" });
    pending.install(&mut player);

    let mut map_changed = false;
    if leave {
        let still_pending = player.field_array("pending").is_some_and(|pending| !pending.is_empty());
        if !still_pending && merchant.portal_item.is_some() && !sky_shop
            && crate::ext::ext_get(state, &["rlv2", "run", "whistleShop"]).as_ref().and_then(Value::as_str)
                == Some(event_index.as_str())
        {
            super::portal::enter_sky(
                state, pkg, &detail, &mut current, &mut player, merchant.portal_item.expect("portal item capability was checked"), now,
            )?;
            crate::ext::ext_remove(state, &["rlv2", "run", "whistleShop"])?;
            let advance = super::choice::advance_after_sky_entry(
                state, pkg, now, &detail, &mut current, &mut player, &event_index,
            )?;
            player["pending"] = Value::Array(advance.events);
            player["state"] = json!(advance.next_state);
            pushes.extend(advance.pushes);
            map_changed = advance.map_changed;
        } else if !still_pending {
            map_changed = advance_after_node_leave(
                state, pkg, now, &theme, &detail, &mut current, &mut player, &event_index,
            )?.apply_transition(&mut player, &mut pushes);
        }
    }

    if let Some(finish)=merchant.finish_venue {
        if player.field_array("pending").is_some_and(|pending| !pending.is_empty()) {
            player["state"] = json!("PENDING");
        }
        map_changed |= finish(state, pkg, now, &mut current, &mut player, &mut pushes)?;
    }
    if current.get("buff") != buff_before.as_ref() {
        state.save_part(RunSection::Buff, &current["buff"])?;
    }
    current["player"] = player.clone();
    if merchant.individual_regions && module_before.as_ref().map(super::exploration::vision_value)
        != current.get("module").map(super::exploration::vision_value)
    {
        super::exploration::refresh_cursor_fog(state, pkg, &mut current)?;
    }
    state.save_changed(&current,RunSection::Troop,&troop_before)?;
    if merchant.dice_refresh && player["pending"].as_array().is_some_and(|events| !events.is_empty()) {
        player["state"] = json!("PENDING");
        current["player"] = player.clone();
    }
    scrap::removal_delta(state, &current)?;
    // Activate the bought ticket in the same candidate; a missing native ticket
    // definition cannot leave the price or shelf committed.
    for ticket_index in ticket_indexes {
        current["player"]=player;
        RuleError::internal_if(
            !super::recruit::activate_recruit_ticket_in_current(state,pkg,now,&ticket_index,&mut current)?,
            "所购招募券无法生成原包候选；未完成购买",
        )?;
        player=current["player"].clone();
    }

    state.save_part(RunSection::Player, player)?;
    state.save_changed(&current, RunSection::Inventory, &inventory_before)?;
    state.save_changed(&current, RunSection::Module, &module_before)?;
    if map_changed || current.get("map") != map_before.as_ref() {
        state.save_present(&current, &[RunSection::Map])?;
    }
    if bought > 0 && !employ {
        run_counter_add(state, &["shopBuy"], bought);
    }
    if sold > 0 {
        run_counter_add(state, &["shopSell"], sold);
    }
    Ok((true, pushes))
}

pub fn buy_goods(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    select: &[String],
    leave: bool,
) -> RuleResult<bool> {
    shop_action(state, pkg, now, select, &[], leave)
}

pub fn leave_shop(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> RuleResult<bool> {
    shop_action(state, pkg, now, &[], &[], true)
}

pub(super) fn project_rogue_6_shelf(current: &mut Value, zone: &str, node: &str, shop: &Value) {
    let goods = shop.field_array("goods")
        .into_iter()
        .flatten()
        .filter(|good| {
            good.field_i64("count")
                .is_some_and(|count| count > 0)
        })
        .filter_map(|good| good.field_str("itemId"));
    let Some(zone_id) = current["map"]["zones"][zone]["id"].as_str() else { return };
    let path = format!("/module/gridZone/zones/{zone_id}/nodes/{node}/content");
    if let Some(content) = current.pointer_mut(&path) {
        content["shop"]["goods"] = json!(goods.collect::<Vec<_>>());
    }
}

fn rogue_6_refresh_remaining(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    shop: &Value,
    node_type: i64,
) -> Option<i64> {
    let limit = super::mercenary::hiring_terms(pkg).ok()?.refresh_limit;
    let remaining = shop["refreshCnt"].as_i64().filter(|count| (1..=limit).contains(count))?;
    let pending = current.pointer("/player/pending")?.as_array()?;
    if pending_has_battle(pending) || find_shop_event(pending) != Some(0) {
        return None;
    }
    if matches!(node_type, EV_SHOP | EV_BATTLE_SHOP) && shop["hasBoss"] == false {
        return None;
    }
    if node_type == super::mercenary::NODE
        || (is_rogue_6_merchant(node_type) && native_growth::run(state, pkg, "rogue_6", Growth::MerchantRefresh) > 0)
    {
        Some(remaining)
    } else {
        None
    }
}

fn rogue_6_refresh_cost(pkg: &Package, current: &Value, node_type: i64, remaining: i64) -> RuleResult<i64> {
    let terms = super::mercenary::hiring_terms(pkg)?;
    let base = terms.refresh_step * (terms.refresh_limit - remaining + 1);
    Ok(super::mercenary::refresh_cost(pkg, current, node_type, base))
}

/// 刷新只更新本节点的货架，不能重开银行、回收或战斗。
pub(super) fn refresh_rogue_6_shelf(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    detail: &Record<'_>,
    shop: &mut Value,
    _now: i64,
    seq: i64,
) -> RuleResult<bool> {
    let Some(CursorNode { node: map_node, .. }) = cursor_node(current) else {
        return Ok(false);
    };
    let node_type = map_node["type"].i64_or_zero();
    let remaining = some_or!(rogue_6_refresh_remaining(state, pkg, current, shop, node_type), return Ok(false));
    require_rogue_6_merchant_stock(node_type)?;
    if node_type != super::mercenary::NODE { return Ok(false); }
    let generation = super::mercenary::hiring_terms(pkg)?.refresh_limit - remaining + 1;
    let next_remaining = remaining - 1;
    let next_price = rogue_6_refresh_cost(pkg, current, node_type, next_remaining)?;
    shop["goods"] = json!(employ_goods(state, pkg, detail, current, seq, generation)?);
    shop["refreshCnt"] = json!(next_remaining);
    shop["refreshCost"] = json!(next_price);
    Ok(true)
}

/// `/rlv2/refreshShop`：r2 先扣骰子并生成 DICE（延迟换货），其余主题直接换货。
pub fn refresh_shop(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<bool> {
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).decide(|candidate, pkg, now|{
        let changed=apply_refresh_shop(candidate,pkg,now)?;
        Ok(if changed {Decision::Commit(true)} else {Decision::Unchanged(false)})
    })
}

fn apply_refresh_shop(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<bool> {
    let theme=common::require_theme(state)?;
    let merchant=policy::require(&theme)?.shop;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    let mut player = common::player_from_current(&current)?;
    let Some(visit) = ShopVisit::front(&player)? else { return Ok(false); };
    let mut pending = PendingQueue::from_player(&player);
    let event_index_text = visit.id.as_str().to_owned();
    let event_index = event_index_text
        .strip_prefix("e_")
        .and_then(|value| value.parse::<i64>().ok()).or_bad_request("商店事件缺少 index")?;
    let shop = visit.shelf;
    if merchant.grid_merchant {
        let mut shop = shop;
        let Some(CursorNode { zone_key: zone, index: node, node: map_node, .. }) = cursor_node(&current) else {
            return Ok(false);
        };
        let node_type = map_node["type"].i64_or_zero();
        if node_type == super::mercenary::NODE { super::mercenary::hiring_terms(pkg)?; }
        let remaining = some_or!(rogue_6_refresh_remaining(state, pkg, &current, &shop, node_type), return Ok(false));
        require_rogue_6_merchant_stock(node_type)?;
        let cost = rogue_6_refresh_cost(pkg, &current, node_type, remaining)?;
        let cost_id = NativeResource::ShopRefresh.require(&detail)?;
        if !pay_shop_price(state, &mut player, &mut current, &detail, &theme, cost_id, cost)
            || !refresh_rogue_6_shelf(state, pkg, &current, &detail, &mut shop, now, event_index)?
        {
            return Ok(false);
        }
        project_rogue_6_shelf(&mut current, &zone, &node, &shop);
        state.save_part(RunSection::Module, current["module"].take())?;
        save_visit_shelf(&mut pending, &visit.id, shop)?;
        pending.install(&mut player);
        state.save_part(RunSection::Player, player)?;
        return Ok(true);
    }
    let pool_config = active_pool_config(state, &theme)?;
    if let Some(venue)=merchant.regional_market {
        if let Some(CursorNode {zone_key:zone,index:node,..})=cursor_node(&current){
            if (venue.is_here)(&current,&zone,&node) {
                let count = shop["refreshCnt"].i64_or_zero();
                let Some(cost) = ShopVisit::published_refresh(&shop) else {
                    return Ok(false);
                };
                if !pay_shop_price(
                    state, &mut player, &mut current, &detail, &theme, venue.refresh_currency, cost,
                ) {
                    return Ok(false);
                }
                let shelf = ShelfGeneration::advance(state, &theme, &visit.id, event_index)?;
                let shop = (venue.stock)(
                    state, pkg, &current, &detail, &zone, &node, now, shelf, false, count - 1,
                )?;
                (venue.save)(state,&zone,&node,&shop)?;
                (venue.project)(&mut current,&zone,&node,&shop);
                save_visit_shelf(&mut pending, &visit.id, shop)?;
                pending.install(&mut player);
                state.save_part(RunSection::Player, player)?;
                state.save_part(RunSection::Inventory, current["inventory"].take())?;
                state.save_part(RunSection::Module, current["module"].take())?;
                run_counter_add(state, &["shopRefresh"], 1);
                return Ok(true);
            }
        }
    }
    let refresh_cnt = shop.field_i64("refreshCnt").unwrap_or(0);
    if refresh_cnt <= 0
        || (merchant.individual_regions && current["game"]["mode"] != "CHALLENGE" && native_growth::run(state,pkg,&theme,Growth::MerchantRefresh) == 0)
        || (merchant.graded_collection && !research_shop_permit(&current, "node_update_6"))
    {
        return Ok(false);
    }
    let method = shop.field_str("refreshMethod")
        .unwrap_or("direct");
    let inventory_before = current.get("inventory").cloned();
    let module_before = current.get("module").cloned();

    if method == "dice" {
        if !merchant.dice_refresh { return Ok(false); }
        // The dice table describes how the shelf is changed, not what can
        // replace it. Reject before consuming a roll that cannot be confirmed.
        local_shelf(pkg)?;
        let dice_group = merchant_dice(pkg)?;
        let quote=ResourceQuote::single(SpendKind::Reroll,1)?;
        if !quote.can_pay_parts(&player,&current) { return Ok(false); }
        let before = current["module"]["dice"]["count"].i64_or_zero();
        play_merchant_dice(pkg,&quote,&mut player,&mut current)?;
        let paid = before.saturating_sub(current["module"]["dice"]["count"].i64_or_zero());
        super::monthly::note_item_use(state, pkg, &current["game"], "DICE_POINT", paid)?;
        let seq = next_event_index(state)?;
        let dice_index = format!("e_{seq}");
        let generation = next_shelf_revision(state, &theme, &visit.id)?;
        let dice_event = json!({
            "index": &dice_index,
            "type": "DICE",
            "content": dice_event_content(
                pkg,
                &theme,
                visit_draw(state, &current, &theme, event_index, generation, &format!("refresh-dice:{}", dice_group.group))?,
                &current,
                &detail,
                &dice_group.group,
                false,
                0,
                Vec::new(),
                pool_config.as_ref(),
            ),
        });
        let mut shop = shop;
        shop["refreshCnt"] = json!(refresh_cnt - 1);
        save_visit_shelf(&mut pending, &visit.id, shop)?;
        RuleError::internal_if(!pending.insert_before(&visit.id, [dice_event]),"刷新骰子的原始货架不存在")?;
        set_event_seq(state, seq + 1)?;
        pending.install(&mut player);
        player["state"] = json!("PENDING");
        current["player"] = player.clone();
        // 延迟换货标记只存在 dnExt，不污染客户端 current。
        crate::ext::ext_set(
            state,
            &["rlv2", "shopRefresh"],
            json!({ "event": event_index_text, "diceEvent": dice_index, "generation": generation }),
        )?;
        state.save_part(RunSection::Player, player)?;
        state.save_changed(&current, RunSection::Module, &module_before)?;
        super::common::run_counter_add(state, &["shopRefresh"], 1);
        return Ok(true);
    }

    let cost = if merchant.regional_market.is_some() {
        some_or!(ShopVisit::published_refresh(&shop), return Ok(false))
    } else { 1 };
    let generation = ShelfGeneration::advance(state, &theme, &visit.id, event_index)?.revision;
    if let Some(cost_id) = NativeResource::ShopRefresh.id(&detail) {
        if !pay_shop_price(state, &mut player, &mut current, &detail, &theme, cost_id, cost) {
            return Ok(false);
        }
    } else if merchant.regional_market.is_some() {
        return Err(RuleError::bad_request("原包缺少商店刷新币种；未刷新货架"));
    }
    let Some(mut rebuilt) = rebuild_shop_for_event(
        state, pkg, now, &theme, &detail, &current, event_index, ShopRound::Direct(generation), pool_config.as_ref(),
    )? else {
        return Ok(false);
    };
    if !investment_suspended(&theme, &current) {
        rebuilt["bank"] = shop["bank"].clone();
    }
    if let Some(venue)=merchant.regional_market {
        rebuilt["refreshCnt"] = json!(refresh_cnt - 1);
        rebuilt["showRefresh"] = json!(refresh_cnt > 1);
        (venue.project_refresh)(pkg,&current,&mut rebuilt,refresh_cnt-1,false);
    }
    if merchant.graded_collection {
        rebuilt["recycleCount"] = shop["recycleCount"].clone();
        sync_rogue_4_recycle(&mut rebuilt, &current, &detail);
    }
    save_visit_shelf(&mut pending, &visit.id, rebuilt)?;
    pending.install(&mut player);
    player["state"] = json!("PENDING");
    current["player"] = player.clone();
    state.save_part(RunSection::Player, player)?;
    state.save_changed(&current, RunSection::Inventory, &inventory_before)?;
    super::common::run_counter_add(state, &["shopRefresh"], 1);
    Ok(true)
}

/// 官服商店战读取当前节点的关卡，缺少 stage 时不能自行选关。
pub fn shop_battle_start(state:&mut PlayerState,_pkg:&Package,_now:i64)->RuleResult<bool>{
    RunTxn::decide(state,|candidate|{
        let changed=apply_shop_battle_start(candidate)?;
        Ok(if changed {Decision::Commit(true)} else {Decision::Unchanged(false)})
    })
}

fn apply_shop_battle_start(state:&mut PlayerState)->RuleResult<bool>{
    let theme = common::require_theme(state)?;
    let current = some_or!(state.get(&["rlv2", "current"]), return Ok(false));
    let mut player = some_or!(current.get("player").cloned(), return Ok(false));
    if player.field_str("state") != Some("PENDING") {
        return Ok(false);
    }
    let Some(visit) = ShopVisit::front(&player)? else {return Ok(false)};
    if !visit.battle {return Ok(false);}
    let mut shop = visit.shelf;
    if shop.field_bool("canBattle") != Some(true)
        || shop["hasBoss"] == false
        || (policy::require(&theme)?.shop.individual_regions && current["game"]["mode"] == "CHALLENGE")
        || investment_suspended(&theme, &current)
    {
        return Ok(false);
    }
    let goods = some_or!(shop.field_array("goods"), return Ok(false));
    let mut add_exclude_list = Vec::with_capacity(goods.len());
    for good in goods {
        let item_id = some_or!(good.field_str("itemId"), return Ok(false));
        add_exclude_list.push(item_id.to_string());
    }
    let Some(CursorNode {node,..}) = cursor_node(&current) else {
        return Ok(false);
    };
    if node.field_str("stage").is_none_or(str::is_empty) {
        return Ok(false);
    };
    let node_type = node.field_i64("type").unwrap_or(0);
    if node_type != EV_BATTLE_SHOP && node_type != EV_SHOP {
        return Ok(false);
    }

    let event_index = next_event_index(state)?;
    if let Some(goods) = shop.get_mut("goods").and_then(Value::as_array_mut) {
        for good in goods {
            good["priceCount"] = json!(0);
            good["_retainDiscount"] = json!(0);
            good["displayPriceChg"] = json!(false);
        }
    }
    shop["canBattle"] = json!(false);
    shop["hasBoss"] = json!(false);
    shop["refreshCnt"] = json!(0);
    shop["showRefresh"] = json!(true);
    if theme == "rogue_6" {
        shop["showRefresh"] = json!(false);
        shop["recycleCount"] = json!(0);
        shop["recycleGoods"] = json!([]);
    }
    if let Some(bank) = shop.get_mut("bank").and_then(Value::as_object_mut) {
        bank.insert("open".into(), json!(false));
        bank.insert("canPut".into(), json!(false));
        bank.insert("canWithdraw".into(), json!(false));
    }
    let mut pending = PendingQueue::from_player(&player);
    save_visit_shelf(&mut pending,&visit.id,shop)?;
    let queued = pending.insert_before(&visit.id, [
        json!({
            "index": format!("e_{event_index}"),
            "type": "BATTLE",
            "content": { "battle": {
                "state": 0,
                "addExcludeList": add_exclude_list,
            } }
        })]);
    RuleError::internal_if(!queued,"商店战斗缺少原始货架")?;
    pending.install(&mut player);
    state.save_part(RunSection::Player, player)?;
    Ok(true)
}
fn take_shop_item(
    draw: &impl Fn(&str) -> Vec<String>,
    kind: &str,
    price: i64,
    rng: &mut SeededRng,
    out: &mut Vec<(String, i64)>,
    pool_config: Option<&RunPoolConfig>,
) {
    let mut pool = draw(kind);
    pool.retain(|id| !out.iter().any(|(selected, _)| selected == id));
    if pool.is_empty() {
        return;
    }
    let index = some_or!(pool_index(rng, &pool, pool_config, item_pool_kind(kind)), return);
    out.push((pool[index].clone(), price));
}
