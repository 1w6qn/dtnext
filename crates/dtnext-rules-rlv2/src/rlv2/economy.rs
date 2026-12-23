use dtnext_rules_core::prelude::*;
use std::collections::BTreeMap;
pub(in crate::rlv2) mod policy {
    //! Static composition only; amounts remain in native data or the existing local policy.
    use dtnext_rules_core::prelude::*;
    use crate::rlv2::{runtime::profile::Topic, shop, trader, recruit};

    pub(in crate::rlv2) struct EconomyRules {
        pub shop: shop::MerchantRules,
        pub bank: trader::BankRules,
        pub recruit: recruit::RecruitRules,
        pub wallet: super::WalletRules,
    }
    pub(in crate::rlv2) fn of(theme:&str)->Option<&'static EconomyRules> {
        Topic::parse(theme).map(|topic|topic.profile().economy)
    }
    pub(in crate::rlv2) fn require(theme:&str)->RuleResult<&'static EconomyRules> {
        of(theme).or_bad_request("当前主题没有集成战略经济规则")
    }
    pub(in crate::rlv2) static ROGUE_1:EconomyRules=EconomyRules{shop:shop::SHOP_1,bank:trader::BANK_1,recruit:recruit::RECRUIT_1,wallet:super::WALLET_1};
    pub(in crate::rlv2) static ROGUE_2:EconomyRules=EconomyRules{shop:shop::SHOP_2,bank:trader::BANK_2,recruit:recruit::RECRUIT_2,wallet:super::WALLET_2};
    pub(in crate::rlv2) static ROGUE_3:EconomyRules=EconomyRules{shop:shop::SHOP_3,bank:trader::BANK_3,recruit:recruit::RECRUIT_3,wallet:super::WALLET_3};
    pub(in crate::rlv2) static ROGUE_4:EconomyRules=EconomyRules{shop:shop::SHOP_4,bank:trader::BANK_4,recruit:recruit::RECRUIT_4,wallet:super::WALLET_4};
    pub(in crate::rlv2) static ROGUE_5:EconomyRules=EconomyRules{shop:shop::SHOP_5,bank:trader::BANK_5,recruit:recruit::RECRUIT_5,wallet:super::WALLET_5};
    pub(in crate::rlv2) static ROGUE_6:EconomyRules=EconomyRules{shop:shop::SHOP_6,bank:trader::BANK_6,recruit:recruit::RECRUIT_6,wallet:super::WALLET_6};
}

use super::battle_reward::gain_rogue_3_totem;
use super::*;

#[derive(Clone, Copy)]
pub(in crate::rlv2) enum NativeResource {
    Gold,
    Hp,
    Shield,
    Hope,
    Divination,
    ShopRefresh,
}

impl NativeResource {
    pub(in crate::rlv2) fn id<'a>(self, detail: &Record<'a>) -> Option<&'a str> {
        detail.table("GameConst")?.nonempty_str(match self {
            Self::Gold => "GoldItemId",
            Self::Hp => "HpItemId",
            Self::Shield => "ShieldItemId",
            Self::Hope => "PopulationItemId",
            Self::Divination => "DivinationKitItemId",
            Self::ShopRefresh => "ShopRefreshCostId",
        })
    }

    pub(in crate::rlv2) fn require<'a>(self, detail: &Record<'a>) -> RuleResult<&'a str> {
        self.id(detail).or_bad_request("原包缺少当前主题资源编号；未执行交易")
    }
}

/// The server prices native inventory, not a display label or a client-supplied amount.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum SpendKind {
    Gold,
    Shield,
    Hp { keep_one: bool },
    HpMax { clamp: bool },
    Hope { reduce_max: bool },
    Reroll,
    Sanity,
    Vision,
    GridSteps,
    Consumable(String),
    BankGold,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ResourceQuote {
    costs: BTreeMap<SpendKind, i64>,
}

#[derive(Clone, Copy)]
enum Part { Player, Current, Bank }

struct Debit<'a> {
    part: Part,
    path: Vec<&'a str>,
    next: i64,
}

fn field<'a>(target: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(target, |row, key| row.get(*key))
}

fn amount(target: &Value, path: &[&str]) -> i64 {
    field(target, path).and_then(Value::as_i64).unwrap_or(0)
}

fn balance(target: &Value, path: &[&str], cost: i64, label: &str) -> RuleResult<i64> {
    field(target, path).and_then(Value::as_i64)
        .and_then(|n| n.checked_sub(cost))
        .filter(|n| *n >= 0)
        .ok_or_else(|| RuleError::bad_request(format!("{label}不足")))
}

impl ResourceQuote {
    pub(super) fn single(kind: SpendKind, amount: i64) -> RuleResult<Self> {
        let mut result=Self::default();
        result.add(kind,amount)?;
        Ok(result)
    }

    pub(super) fn add(&mut self, kind: SpendKind, amount: i64) -> RuleResult<()> {
        RuleError::reject_if(amount<0 || matches!(&kind,SpendKind::Consumable(id) if id.is_empty()), "资源报价无效")?;
        if amount>0 {
            let old=self.costs.entry(kind).or_default();
            *old=old.checked_add(amount).or_bad_request("资源报价超限")?;
        }
        Ok(())
    }

    pub(super) fn can_pay_parts(&self, player: &Value, current: &Value) -> bool {
        self.prepare(player,current,None).is_ok()
    }

    pub(super) fn pay_parts(&self, player: &mut Value, current: &mut Value) -> RuleResult {
        self.write(player,current,None)
    }

    pub(super) fn pay_bank_parts(&self, player: &mut Value, current: &mut Value, bank: &mut Value) -> RuleResult {
        self.write(player,current,Some(bank))
    }

    fn prepare<'a>(&'a self, player:&Value, current:&Value, bank:Option<&Value>) -> RuleResult<Vec<Debit<'a>>> {
        use SpendKind::*;
        let mut out=Vec::with_capacity(self.costs.len()+2);
        let cost=|kind| self.costs.get(&kind).copied().unwrap_or(0);
        let reserve = cost(Hp {keep_one:true});
        let hp = reserve.checked_add(cost(Hp {keep_one:false})).or_bad_request("目标生命报价超限")?;
        let clamp = cost(HpMax {clamp:true});
        let strict = cost(HpMax {clamp:false});
        let max = clamp.checked_add(strict).or_bad_request("目标生命上限报价超限")?;
        if hp>0 || max>0 {
            let hp_path=["property","hp","current"];
            let max_path=["property","hp","max"];
            let mut next = balance(player,&hp_path,hp,"目标生命")?;
            RuleError::reject_if(reserve>0 && next==0, "目标生命至少保留 1")?;
            if max>0 {
                let new_max=balance(player,&max_path,max,"目标生命上限")?;
                RuleError::reject_if(new_max<=0 || (strict>0 && next>new_max), "目标生命上限不足")?;
                next=next.min(new_max);
                out.push(Debit {part:Part::Player,path:max_path.to_vec(),next:new_max});
            }
            out.push(Debit {part:Part::Player,path:hp_path.to_vec(),next});
        }
        let hope = cost(Hope {reduce_max:false});
        let cap = cost(Hope {reduce_max:true});
        if hope>0 || cap>0 {
            let cost_path=["property","population","cost"];
            let max_path=["property","population","max"];
            let used=field(player,&cost_path).and_then(Value::as_i64).filter(|n|*n>=0).or_bad_request("希望数据缺失")?;
            let limit=field(player,&max_path).and_then(Value::as_i64).filter(|n|*n>=0).or_bad_request("希望数据缺失")?;
            let after_max=limit.checked_sub(cap).or_bad_request("希望上限不足")?;
            let after_used=used.checked_add(hope).or_bad_request("希望报价超限")?;
            RuleError::reject_if(after_max<after_used, "希望不足")?;
            if hope>0 { out.push(Debit {part:Part::Player,path:cost_path.to_vec(),next:after_used}); }
            if cap>0 { out.push(Debit {part:Part::Player,path:max_path.to_vec(),next:after_max}); }
        }
        for (kind,&cost) in &self.costs {
            let (part,path,label) = match kind {
                Gold => (Part::Player,vec!["property","gold"],"源石锭"),
                Shield => (Part::Player,vec!["property","shield"],"护盾"),
                Reroll => (Part::Current,vec!["module","dice","count"],"掷骰次数"),
                Sanity => (Part::Current,vec!["module","san","sanity"],"灯火"),
                Vision => (Part::Current,vec!["module","vision","value"],"抗干扰指数"),
                GridSteps => (Part::Current,vec!["module","gridZone","stepRemain"],"行动力"),
                Consumable(id) => (Part::Current,vec!["inventory","consumable",id.as_str()],"消耗品"),
                BankGold => (Part::Bank,vec!["current"],"银行余额"),
                Hp{..}|HpMax{..}|Hope{..} => continue,
            };
            let source = match part {
                Part::Player=>player, Part::Current=>current,
                Part::Bank=>bank.or_bad_request("银行费用只适用于银行交易")?,
            };
            out.push(Debit{part,next:balance(source,&path,cost,label)?,path});
        }
        Ok(out)
    }

    fn write(&self, player:&mut Value,current:&mut Value,mut bank:Option<&mut Value>) -> RuleResult {
        let writes = self.prepare(player,current,bank.as_deref())?;
        for debit in writes {
            let root = match debit.part {
                Part::Player=>&mut *player, Part::Current=>&mut *current,
                Part::Bank=>bank.as_deref_mut().expect("bank debit was validated"),
            };
            let slot=debit.path.iter().fold(root,|v,k|v.get_mut(*k).expect("debit path was validated"));
            *slot=json!(debit.next);
        }
        Ok(())
    }
}

pub(super) fn available_hope(player:&Value) -> i64 {
    amount(player,&["property","population","max"])
        .saturating_sub(amount(player,&["property","population","cost"]))
        .max(0)
}

/// The caller owns the candidate transaction and the pending event/stock receipt.
/// No grant can precede validation and payment of the entire quote.
pub(super) struct TradePlan {
    quote: ResourceQuote,
    grants: Vec<Value>,
}

impl TradePlan {
    pub(super) fn new(quote: ResourceQuote, grants: Vec<Value>) -> Self {
        Self {quote,grants}
    }

    pub(super) fn commit(
        &self, rewards:&RunRewards<'_>, state:&mut PlayerState, player:&mut Value, current:&mut Value,
    ) -> RuleResult<Vec<Value>> {
        self.commit_with(rewards,state,player,current,|_,_,_| Ok(Vec::new()))
    }

    pub(super) fn commit_with(
        &self, rewards:&RunRewards<'_>, state:&mut PlayerState, player:&mut Value, current:&mut Value,
        after_payment:impl FnOnce(&mut PlayerState,&mut Value,&mut Value)->RuleResult<Vec<Value>>,
    ) -> RuleResult<Vec<Value>> {
        self.quote.pay_parts(player,current)?;
        if rewards.theme == "rogue_5" {
            // Only direct HP payments count, not a lowered cap, damage or grants.
            let paid = self.quote.costs.iter()
                .filter_map(|(kind, count)| matches!(kind, SpendKind::Hp { .. }).then_some(*count))
                .fold(0i64, i64::saturating_add);
            super::rogue_5_combat::record_hp_cost(rewards.pkg, current, paid);
        }
        let mut pushes=after_payment(state,player,current)?;
        for item in &self.grants {
            pushes.extend(rewards.item(state,player,current,item)?);
        }
        Ok(pushes)
    }
}

/// This is the cause of the receipt, independent of whether the run is in INIT.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::rlv2) enum RewardSource {
    PresetInitial, Band, Effect, Battle, Shop, Scene, LevelUp, Module,
}

impl RewardSource {
    pub(in crate::rlv2) fn record_challenge(self, pkg: &Package, current: &Value, player: &mut Value, kind: &str, applied: i64) {
        if self == Self::PresetInitial || applied == 0 { return; }
        let (fact, amount) = if applied > 0 { ("ITEM_GET", applied) } else { ("ITEM_COST", applied.saturating_neg()) };
        super::rogue_2_modes::progress(pkg, current, player, fact, kind, amount);
    }

    fn ticket(self) -> super::recruit::TicketSource {
        match self {
            Self::Effect | Self::Band => super::recruit::TicketSource::Buff,
            Self::Shop => super::recruit::TicketSource::Shop,
            _ => super::recruit::TicketSource::Battle,
        }
    }
}

#[derive(Default)]
pub(crate) struct RewardFlow {
    pub(super) effects: super::content::RequestEffects,
    next_fact: std::cell::Cell<u64>,
    active: std::cell::RefCell<Vec<GrantFact>>,
    emitting: std::cell::RefCell<Vec<(String, usize)>>,
}

struct GrantFact {
    sequence: u64,
    parent: Option<u64>,
    source: RewardSource,
    item: String,
    actual: Option<String>,
    cause: Option<(String,usize)>,
    dispatched: std::collections::BTreeSet<(String,usize)>,
    direction: i64,
    // A level transition can legitimately produce EXP more than once in one chain.
    level: Option<i64>,
}

pub(in crate::rlv2) struct EffectScope<'a>(&'a RewardFlow);

impl Drop for EffectScope<'_> {
    fn drop(&mut self) { self.0.emitting.borrow_mut().pop().expect("paired acquisition"); }
}

struct GrantScope<'a> { flow: &'a RewardFlow, sequence: u64 }

impl Drop for GrantScope<'_> {
    fn drop(&mut self) {
        let mut active = self.flow.active.borrow_mut();
        let ended = active.pop().expect("reward scope is paired with its entry");
        debug_assert_eq!(ended.sequence, self.sequence);
        debug_assert_eq!(ended.parent, active.last().map(|entry| entry.sequence));
    }
}

impl RewardFlow {
    /// One application per fact, source instance and authored row; identical keys at distinct ordinals survive.
    pub(in crate::rlv2) fn effect(&self, instance: &str, definition: &str, ordinal: usize) -> Option<EffectScope<'_>> {
        if let Some(fact) = self.active.borrow_mut().last_mut() {
            if !fact.dispatched.insert((instance.to_owned(),ordinal)) { return None; }
        }
        self.emitting.borrow_mut().push((definition.to_owned(),ordinal));
        Some(EffectScope(self))
    }

    fn enter(&self, requested: RewardSource, id: &str, actual: Option<&str>, count: i64, level: Option<i64>)
        -> RuleResult<(GrantScope<'_>, RewardSource)> {
        let mut stack = self.active.borrow_mut();
        let source = if !stack.is_empty() && requested != RewardSource::LevelUp { RewardSource::Effect } else { requested };
        let cause = self.emitting.borrow().last().cloned();
        let direction = count.signum();
        let level = (source == RewardSource::LevelUp).then_some(level).flatten();
        let parent = stack.last().map(|entry| entry.sequence);
        // Only ongoing ancestors matter; sequential instances and independent payments are never deduplicated.
        if source == RewardSource::Effect || source == RewardSource::LevelUp {
            RuleError::reject_if(stack.iter().any(|entry| {
                entry.source == source && entry.item == id && entry.actual.as_deref() == actual
                    && entry.direction == direction && entry.level == level && entry.cause == cause
            }), &format!("集成战略奖励触发形成循环：{id}"))?;
        }
        let sequence = self.next_fact.get().checked_add(1).or_internal("奖励事实编号已耗尽")?;
        self.next_fact.set(sequence);
        stack.push(GrantFact { sequence, parent, source, item: id.to_owned(), actual: actual.map(str::to_owned), cause, dispatched: Default::default(), direction, level });
        Ok((GrantScope { flow: self, sequence }, source))
    }
}

#[derive(Clone, Copy)]
pub(super) struct RunRewards<'a> {
    pkg: &'a crate::Context<'a>,
    theme: &'a str,
    detail: &'a Record<'a>,
    now: i64,
    source: RewardSource,
    posted: bool,
}

impl<'a> RunRewards<'a> {
    pub(super) fn new(pkg: &'a crate::Context<'a>, theme: &'a str, detail: &'a Record<'a>, now: i64) -> Self {
        Self { pkg, theme, detail, now, source: RewardSource::Module, posted: false }
    }

    pub(super) fn from_source(self, source: RewardSource) -> Self {
        Self { source, posted: false, ..self }
    }

    pub(super) fn from_level_up(self) -> Self {
        self.from_source(RewardSource::LevelUp)
    }

    pub(super) fn from_posted_battle(self) -> Self {
        Self { source: RewardSource::Battle, posted: true, ..self }
    }

    pub(super) fn item(self, state: &mut PlayerState, player: &mut Value, current: &mut Value, item: &Value) -> RuleResult<Vec<Value>> {
        let id = item.field_str("id").filter(|id| !id.is_empty()).or_bad_request("奖励缺少物品编号")?;
        self.apply(state, player, current, id, item.field_i64("count").unwrap_or(1), item.field_str("_actual_id"))
    }

    pub(super) fn give(self, state: &mut PlayerState, player: &mut Value, current: &mut Value, id: &str, count: i64) -> RuleResult<Vec<Value>> {
        self.apply(state, player, current, id, count, None)
    }

    /// Unlike a quoted purchase, passive loss never requires a balance the player does not have.
    fn lose(self, state: &mut PlayerState, player: &mut Value, current: &mut Value, id: &str, requested: i64) -> RuleResult<Vec<Value>> {
        RuleError::reject_if(requested < 0, "被动损失数量不能为负")?;
        let kind = roguelike_item_type(self.pkg, self.detail, id).or_bad_request("原包中找不到损失物品")?;
        let available = match kind.as_str() {
            "GOLD" => player["property"]["gold"].as_i64(),
            "POPULATION" => Some(available_hope(player)),
            "SHIELD" => player["property"]["shield"].as_i64(),
            "HP" => player["property"]["hp"]["current"].as_i64().map(|n| n.saturating_sub(1)),
            "HPMAX" => player["property"]["hp"]["max"].as_i64().map(|n| n.saturating_sub(1)),
            "DICE_POINT" => current["module"]["dice"]["count"].as_i64(),
            "SAN_POINT" => current["module"]["san"]["sanity"].as_i64(),
            "VISION" => current["module"]["vision"]["value"].as_i64(),
            _ => None,
        };
        let loss = available.map_or(requested, |balance| requested.min(balance.max(0)));
        self.from_source(RewardSource::Effect).give(state, player, current, id, -loss)
    }

    fn apply(self, state: &mut PlayerState, player: &mut Value, current: &mut Value, id: &str, count: i64,
        actual: Option<&str>) -> RuleResult<Vec<Value>> {
        if count == 0 { return Ok(Vec::new()); }
        let creates_instances = count > 1 && matches!(
            roguelike_item_type(self.pkg, self.detail, id).as_deref(), Some("RELIC" | "LEGACY")
        );
        let copies = if creates_instances { count } else { 1 };
        let amount = if creates_instances { 1 } else { count };
        let mut pushes = Vec::new();
        for _ in 0..copies {
            let (_scope, source) = self.pkg.reward_flow.enter(self.source, id, actual, amount, player["property"].field_i64("level"))?;
            pushes.extend(grant_reward_item(Self { source, ..self }, state, player, current, id, amount, actual)?);
        }
        Ok(pushes)
    }
}

pub(super) fn locked_chest_quote(detail:&Record<'_>,_theme:&str)->RuleResult<ResourceQuote>{
    let consts=detail.table("GameConst").or_bad_request("原包缺少秘匣配置")?;
    let id=consts.nonempty_str("ChestKeyItemId").or_bad_request("原包缺少秘匣的消耗品")?;
    let count=consts.i64("ChestKeyCnt").filter(|n|*n>0).or_bad_request("原包缺少秘匣消耗数量")?;
    ResourceQuote::single(SpendKind::Consumable(id.to_owned()),count)
}


#[derive(Clone,Copy)]
enum CreditCounter { Omit, WhileExploring, AfterOpeningZone, Collection, All }
#[derive(Clone,Copy)]
enum DebitCounter { Omit, WhileExploring, All }

#[derive(Clone,Copy)]
pub(in crate::rlv2) struct WalletRules {
    credit:fn(&mut PlayerState,&mut Value,i64),
    count_credit:CreditCounter,
    count_debit:DebitCounter,
    count_bank_receipt:bool,
    shop_gold:Option<fn(&mut PlayerState,&mut Value,i64)>,
    shop_hp:Option<fn(&mut PlayerState,i64)>,
    record_capacity:Option<fn(&mut PlayerState,&Value)->RuleResult>,
    adjust_award:Option<fn(&Package,&Value,&str,i64)->i64>,
}

const BASE_WALLET:WalletRules=WalletRules {
    credit:|_,player,n|add_property_i64(player,"gold",n),
    count_credit:CreditCounter::Omit,count_debit:DebitCounter::Omit,count_bank_receipt:false,
    shop_gold:None,shop_hp:None,record_capacity:None,adjust_award:None,
};
fn count_shop_gold(state:&mut PlayerState,_player:&mut Value,count:i64) {run_counter_add(state,&["goldSpent"],count);}
fn count_band_shop_gold(state: &mut PlayerState, player: &mut Value, count: i64) {
    count_shop_gold(state, player, count);
    run_counter_add(state, &["bandProgress", "merchantGold"], count);
}
pub(in crate::rlv2) const WALLET_1:WalletRules=WalletRules{
    count_credit:CreditCounter::WhileExploring,count_debit:DebitCounter::WhileExploring,
    shop_gold:Some(count_shop_gold),adjust_award:Some(super::rogue_1_battle::award_gold),..BASE_WALLET
};
pub(in crate::rlv2) const WALLET_2:WalletRules=WalletRules{
    count_credit:CreditCounter::AfterOpeningZone,
    shop_gold:Some(|state,player,n|{
        super::rogue_2_commission::gold_spent(player,n);
        super::rogue_2_archive::shop_spend(state,n);
    }),shop_hp:Some(super::rogue_2_archive::lose_hp),
    record_capacity:Some(super::rogue_2_archive::record_capacity),..BASE_WALLET
};
pub(in crate::rlv2) const WALLET_3:WalletRules=WalletRules{
    credit:super::rogue_3_modes::grant_gold,..BASE_WALLET
};
pub(in crate::rlv2) const WALLET_4:WalletRules=WalletRules{
    count_credit:CreditCounter::Collection,count_debit:DebitCounter::All,shop_gold:Some(count_band_shop_gold),..BASE_WALLET
};
pub(in crate::rlv2) const WALLET_5:WalletRules=WalletRules{
    count_credit:CreditCounter::All,count_debit:DebitCounter::All,count_bank_receipt:true,shop_gold:Some(count_band_shop_gold),
    shop_hp:Some(|state,n|run_counter_add(state,&["hpSpent"],n)),adjust_award:Some(super::rogue_5_copper::gain_count),..BASE_WALLET
};
pub(in crate::rlv2) const WALLET_6:WalletRules=WalletRules{
    count_debit:DebitCounter::All,shop_gold:Some(count_shop_gold),
    record_capacity:Some(|state,p|super::rogue_6_relic_archive::record_max(state,"maxCapacity",p["capacity"].i64_or_zero())),..BASE_WALLET
};
fn wallet(theme:&str)->WalletRules {policy::of(theme).map_or(BASE_WALLET,|rules|rules.wallet)}

pub(super) fn record_shop_payment(state:&mut PlayerState,player:&mut Value,theme:&str,currency:&SpendKind,n:i64) {
    let w=wallet(theme);
    match currency {
        SpendKind::Gold=>{if let Some(record)=w.shop_gold{record(state,player,n);}}
        SpendKind::Hp{..}=>{if let Some(record)=w.shop_hp{record(state,n);}}
        _=>{}
    }
}

fn record_capacity(state:&mut PlayerState,theme:&str,player:&Value)->RuleResult {
    if let Some(record)=wallet(theme).record_capacity {record(state,&player["property"])?;}
    Ok(())
}

pub(super) fn credit_gold(state:&mut PlayerState,player:&mut Value,theme:&str,count:i64,bank_receipt:bool) {
    let rules=wallet(theme);
    (rules.credit)(state,player,count);
    if bank_receipt {
        if rules.count_bank_receipt {run_counter_add(state,&["goldGained"],count);}
        return;
    }
    let exploring=player["state"]!="INIT";
    if count>0 {
        match rules.count_credit {
            CreditCounter::WhileExploring if exploring=>run_counter_add(state,&["goldGained"],count),
            CreditCounter::Collection=>run_counter_add(state,&["sarkaz","goldGained"],count),
            CreditCounter::AfterOpeningZone if player["cursor"]["zone"].i64_or_zero()>0=>run_counter_add(state,&["goldEarned"],count),
            CreditCounter::All=>run_counter_add(state,&["goldGained"],count),
            _=>{}
        }
    } else if count<0 && (matches!(rules.count_debit,DebitCounter::All)
        || (exploring && matches!(rules.count_debit,DebitCounter::WhileExploring))) {
        run_counter_add(state,&["goldSpent"],count.saturating_neg());
    }
}

impl RunRewards<'_> {
    /// Opening, battle and shop rewards all arrive here after creating a real collectible instance.
    fn on_acquire(self, state: &mut PlayerState, player: &mut Value, current: &mut Value, source: &str, slot: &str, occurrence:&str,
        program: &content::EffectDefinitionSet) -> RuleResult<Vec<Value>> {
        use content::Acquisition::*;
        let mut pushes = Vec::new();
        for (ordinal, op) in &program.acquisition {
            let Some(_scope) = self.pkg.reward_flow.effect(slot,source,*ordinal) else { continue };
            match op {
                Grant { id, count } | Loss { id, count } => {
                    let loss = matches!(op, Loss { .. });
                    let kind = roguelike_item_type(self.pkg,self.detail,id);
                    if self.theme == "rogue_3" && kind.is_none() {
                        // Native rows name this draw but do not necessarily provide an authoritative pool.
                        if !loss {
                            crate::ext::ext_set(state,&["rlv2","run","deferredAcquisitions",occurrence,&ordinal.to_string()],
                                json!({"id":id,"count":count}))?;
                        }
                        continue;
                    }
                    if self.theme == "rogue_1" && !loss && kind.as_deref() == Some("HP") {
                        let previous=player["property"]["hp"]["current"].i64_or_zero();
                        apply_resource_gain(&mut player["property"],self.detail,id,*count);
                        let gained=player["property"]["hp"]["current"].i64_or_zero().saturating_sub(previous);
                        super::settle::record_step_gain(state,player,id,"HP",gained)?;
                    } else if loss {
                        pushes.extend(self.lose(state,player,current,id,*count)?);
                        if self.theme=="rogue_3" && kind.as_deref()==Some("HPMAX") {
                            for key in ["current","max"] { let hp=&mut player["property"]["hp"][key]; *hp=json!(hp.as_i64().unwrap_or(1).max(1)); }
                        }
                    } else {
                        pushes.extend(self.give(state,player,current,id,*count)?);
                    }
                }
                Convert { from,to } if NativeResource::Hp.id(self.detail)==Some(from.as_str())
                    && NativeResource::Shield.id(self.detail)==Some(to.as_str()) => {
                    let transferred = player["property"]["hp"]["current"].i64_or_zero().saturating_sub(1).max(0);
                    add_hp(player,"current",-transferred);
                    add_property_i64(player,"shield",transferred);
                }
                Mutation(count) if self.theme=="rogue_2" => {
                    let run=super::random::RunRandom::load(state)?;
                    for n in 0..*count {
                        let seed=run.derive(super::random::RngDomain::Mechanism,&["acquire",occurrence,&ordinal.to_string(),&n.to_string()]);
                        dice::grant_immediate_mutation(state,self.pkg,self.detail,current,seed as i64,source)?;
                    }
                }
                Virtue(count) if self.theme=="rogue_2" => {
                    let seed=super::random::RunRandom::load(state)?.derive(super::random::RngDomain::Mechanism,
                        &["acquire",occurrence,&ordinal.to_string(),"virtues"]);
                    let before:std::collections::BTreeSet<_>=current["buff"]["squadBuff"].array_items().filter_map(Value::as_str).map(str::to_owned).collect();
                    dice::grant_immediate_virtues(self.detail,current,seed as i64,source,*count);
                    let gained:Vec<_>=current["buff"]["squadBuff"].array_items().filter_map(Value::as_str)
                        .filter(|virtue|!before.contains(*virtue)).map(str::to_owned).collect();
                    if !gained.is_empty() {
                        let pool=super::active_pool_config(state,self.theme)?;
                        let event=format!("acquire/{occurrence}/{ordinal}");
                        pushes.extend(super::rogue_2_modes::apply_virtue_effects(state,self.pkg,self.detail,current,player,self.now,&event,&gained,pool.as_ref())?);
                    }
                }
                UpgradeDice if self.theme=="rogue_2" => super::rogue_2_combat::upgrade_dice(self.pkg,current),
                Pacify if self.theme=="rogue_5" => super::rogue_5_copper::pacify(state,self.pkg,current)?,
                _ => {}
            }
        }
        Ok(pushes)
    }
}


/// Public r_N slots may be reused after selling/removing the latest relic. Scope only this
/// item's occurrence; unrelated gains must not perturb its random result or overwrite its receipt.
pub(in crate::rlv2) fn acquisition_key(state:&mut PlayerState,slot:&str,id:&str)->RuleResult<String> {
    let path=&["rlv2","run","acquisitionSerial",slot,id];
    let next=crate::ext::ext_get_i64(state,path).unwrap_or(0).checked_add(1).or_internal("藏品取得序号已耗尽")?;
    crate::ext::ext_set_i64(state,path,next)?;
    Ok(format!("{id}/{slot}/{next}"))
}

#[derive(serde::Serialize,serde::Deserialize)]
struct SquadUse {
    event: String,
    used: i64,
}

fn positive_parameter(row:&content::RelicBuff,key:&str)->Option<i64> {
    row.num(key).filter(|v| v.is_finite() && v.fract()==0.0 && *v>0.0 && *v<i64::MAX as f64).map(|v|v as i64)
}

/// Register the grant, not merely the presence of an old public squad marker.
pub(in crate::rlv2) fn register_squad_uses(state:&mut PlayerState,pkg:&crate::Context<'_>, current:&Value,
    event:&str, virtues:&[String])->RuleResult {
    let Some(theme)=current["game"].field_str("theme") else { return Ok(()) };
    for (id,ordinal,row) in content::squad_triggers(pkg,theme,virtues.iter().map(String::as_str),"battle_extra_exp") {
        if positive_parameter(&row,"limit").is_none() || positive_parameter(&row,"count").is_none() { continue; }
        let ordinal=ordinal.to_string();
        let path=&["rlv2","run","squadUses",id.as_str(),ordinal.as_str()];
        if !crate::ext::ext_read::<SquadUse>(state,path)?.is_some_and(|entry|entry.event==event) {
            crate::ext::ext_write(state,path,&SquadUse { event:event.to_owned(),used:0 })?;
        }
    }
    Ok(())
}

/// Called only from an accepted, experience-bearing battle result. The associated grant receipt is durable.
pub(in crate::rlv2) fn take_squad_battle_experience(state:&mut PlayerState,pkg:&crate::Context<'_>,theme:&str)->RuleResult<i64> {
    let Some(squads)=state.get(&["rlv2","current","buff","squadBuff"]) else { return Ok(0) };
    let mut fixed=0_i64;
    for (id,ordinal,row) in content::squad_triggers(pkg,theme,squads.array_items().filter_map(Value::as_str),"battle_extra_exp") {
        let (Some(limit),Some(amount))=(positive_parameter(&row,"limit"),positive_parameter(&row,"count")) else { continue; };
        let ordinal=ordinal.to_string();
        let path=&["rlv2","run","squadUses",id.as_str(),ordinal.as_str()];
        let Some(mut entry)=crate::ext::ext_read::<SquadUse>(state,path)? else { continue; };
        if entry.used<0 || entry.used>=limit { continue; }
        entry.used+=1;
        crate::ext::ext_write(state,path,&entry)?;
        fixed=fixed.saturating_add(amount);
    }
    Ok(fixed)
}

fn grant_reward_item(
    grant: RunRewards<'_>,
    state: &mut PlayerState,
    player: &mut Value,
    current: &mut Value,
    id: &str,
    count: i64,
    actual: Option<&str>,
) -> RuleResult<Vec<Value>> {
    let RunRewards { pkg, theme, detail, now, source, posted } = grant;
    let mut pushes = Vec::new();
    let count = if source == RewardSource::LevelUp || posted && theme == "rogue_1" {
        count
    } else {
        wallet(theme).adjust_award.map_or(count, |adjust| adjust(pkg, current, id, count))
    };
    let grant = grant.from_source(RewardSource::Effect);
    let kind = roguelike_item_type(pkg, detail, id)
        .ok_or_else(|| RuleError::bad_request(format!("当前主题原包没有奖励物品：{id}")))?;
    let measure = |player: &Value, current: &Value| -> Option<i64> {
        match kind.as_str() {
            "GOLD" => player["property"]["gold"].as_i64(),
            "HP" => player["property"]["hp"]["current"].as_i64(),
            "HPMAX" => player["property"]["hp"]["max"].as_i64(),
            "SHIELD" => player["property"]["shield"].as_i64(),
            "POPULATION" => Some(available_hope(player)),
            "SQUAD_CAPACITY" => player["property"]["capacity"].as_i64(),
            "SAN_POINT" => current["module"]["san"]["sanity"].as_i64(),
            "DICE_POINT" => current["module"]["dice"]["count"].as_i64(),
            "KEY_POINT" => Some(current["inventory"]["consumable"][id].i64_or_zero()),
            "RECRUIT_TICKET" | "UPGRADE_TICKET" => Some(current["inventory"]["recruit"].object_values().filter(|row|row["id"]==id).count() as i64),
            "VISION" if theme=="rogue_3" => current["module"]["vision"]["value"].as_i64(),
            "CHAOS_PURIFY" if theme=="rogue_3" => current["module"]["chaos"]["value"].as_i64().map(i64::saturating_neg),
            "TOTEM" if theme=="rogue_3" => current["module"]["totem"]["totemPiece"].as_array().map(|pieces|pieces.len() as i64),
            _ => None,
        }
    };
    let before = measure(player,current);
    let rogue_1_exploring = theme == "rogue_1" && player["state"] != "INIT";
    match kind.as_str() {
        "GOLD" => credit_gold(state,player,theme,count,false),
        "HP" => {
            let before = player["property"]["hp"]["current"].i64_or_zero();
            add_hp(player, "current", count);
            if theme != "rogue_1" || player["property"]["hp"]["max"].i64_or_zero() > 0 {
                clamp_hp_current(player);
            }
            if count < 0 {
                let after = player["property"]["hp"]["current"].as_i64().unwrap_or(before);
                let paid = before.saturating_sub(after);
                match theme {
                    "rogue_2" => super::rogue_2_archive::lose_hp(state, paid),
                    // Coin-triggered signed HP changes take this path. Quote
                    // payments never enter the reward leg as negative HP.
                    "rogue_5" => { super::rogue_5_combat::record_hp_cost(pkg, current, paid); }
                    _ => {}
                }
            }
        }
        "HPMAX" => {
            if theme == "rogue_2" && count < 0 {
                let before = player["property"]["hp"]["current"].i64_or_zero();
                let maximum = player["property"]["hp"]["max"].as_i64().unwrap_or(1);
                player["property"]["hp"]["max"] = json!(maximum.saturating_add(count).max(1));
                clamp_hp_current(player);
                let after = player["property"]["hp"]["current"].as_i64().unwrap_or(before);
                super::rogue_2_archive::lose_hp(state, before.saturating_sub(after));
            } else {
                add_hp(player, "current", count);
                add_hp(player, "max", count);
            }
        }
        "POPULATION" => {
            if (matches!(theme, "rogue_2" | "rogue_6") || rogue_1_exploring) && count > 0 {
                run_counter_add(state, &["hopeGained"], count);
            }
            let key = if count >= 0 { "max" } else { "cost" };
            let delta = if count >= 0 { count } else { -count };
            if let Some(property) = player.get_mut("property").filter(|v| v.is_object()) {
                let population = &mut property["population"];
                if !population.is_object() {
                    *population = json!({});
                }
                common::increment(&mut population[key], delta);
            }
        }
        "EXP" => {
            if theme == "rogue_2" && count > 0 {
                run_counter_add(state, &["expEarned"], count);
            }
            let before = player["property"]["level"].as_i64().unwrap_or(1);
            let rows = super::battle::player_level_table(detail);
            add_property_i64(player, "exp", count);
            if player["property"].is_object() {
                let mut property = player["property"].clone();
                let limit = property["maxLevel"].as_i64().unwrap_or(i64::MAX);
                let exp = property["exp"].i64_or_zero();
                let (level, exp) = super::battle::advance_levels(&rows, before, limit, exp, |row| {
                    if row.population_up != 0 {
                        RewardSource::LevelUp.record_challenge(pkg, current, player, "POPULATION", row.population_up);
                        if matches!(theme, "rogue_2" | "rogue_6") || rogue_1_exploring {
                            run_counter_add(state, &["hopeGained"], row.population_up);
                        }
                    }
                    row.apply_stats(&mut property, i64::saturating_add);
                });
                if matches!(theme, "rogue_4" | "rogue_5" | "rogue_6") {
                    run_counter_add(state, &["levelUps"], (level - before).max(0));
                }
                property["level"] = json!(level);
                property["exp"] = json!(exp);
                player["property"] = property;
                if theme == "rogue_5" {
                    super::rogue_5_combat::level_rewards(state, pkg, current, player, before, now)?;
                }
                if theme == "rogue_6" {
                    super::rogue_6_relics::triggers::level_rewards(pkg, current, player, before);
                }
                record_capacity(state, theme, player)?;
            }
        }
        "SQUAD_CAPACITY" => {
            add_property_i64(player, "capacity", count);
            record_capacity(state, theme, player)?;
        }
        "SHIELD" => add_property_i64(player, "shield", count),
        "RELIC" | "LEGACY" => {
            if count <= 0 { return Err(RuleError::bad_request("失去藏品需要具体实例")); }
            let id = actual.unwrap_or(id);
            let id = if matches!(theme, "rogue_3" | "rogue_4" | "rogue_5") {
                match content::resolve_relic_family(pkg, current, id) {
                    Some(_) if count <= 0 || content::has_relic_family(pkg, current, id) => {
                        return Ok(pushes);
                    }
                    Some(effective) => effective,
                    None => id,
                }
            } else {
                id
            };
            if theme == "rogue_3" && count > 0 && player["state"].as_str() != Some("INIT") {
                run_counter_add(state, &["samiRelics"], count);
            }
            if theme == "rogue_6" {
                let family = super::rogue_6_relics::base_id(id);
                let held = |run: &Value| super::rogue_6_relics::instances(run).filter(|(_, slot)|
                    slot["id"].as_str().map(super::rogue_6_relics::base_id) == Some(family)).count();
                let before = held(current);
                pushes.extend(super::rogue_6_relics::gain(state, pkg, detail, current, player, id, now)?);
                if held(current) == before { return Ok(pushes); }
                source.record_challenge(pkg,current,player,&kind,1);

            } else {
                let program = content::acquisition(pkg,current,theme,id);
                let slot = next_slot_index(current["inventory"]["relic"].object_entries().map(|(key,_)| key),"r_",0);
                gain_exploration_relic(state, pkg, current, theme, id, now)?;
                source.record_challenge(pkg,current,player,&kind,1);
                super::settle::record_step_gain(state, player, id, &kind,1)?;
                if theme == super::rogue_4_mechanics::THEME {
                    pushes.extend(super::rogue_4_relics::on_gain(state,pkg,detail,current,player,id,now)?);
                } else {
                    let occurrence=acquisition_key(state,&slot,id)?;
                    if theme=="rogue_1" && rogue_1_exploring { run_counter_add(state,&["gainedRelics"],1); }
                    if theme=="rogue_5" {
                        if let Some(layer) = program.as_deref().and_then(|p|p.initial_layer) {
                            if let Some(row) = current["inventory"]["relic"].get_mut(&slot).filter(|r|r["id"]==id && r.get("layer").is_none()) {
                                row["layer"]=json!(layer);
                            }
                        }
                        super::portal::apply_sky_acquisition(state,pkg,current,player,id,&occurrence)?;
                    }
                    if let Some(program) = program {
                        pushes.extend(grant.on_acquire(state,player,current,id,&slot,&occurrence,&program)?);
                    }
                    if theme=="rogue_2" {
                        pushes.extend(super::rogue_2_story::relic_ending_preview(detail,current,player,id));
                    }
                    if theme=="rogue_5" {
                        super::rogue_5_mechanics::on_story_relic(current,player,id);
                        let seed=super::random::RunRandom::load(state)?.derive(super::random::RngDomain::Reward,&["acquire",&occurrence,"item-multiplier"]);
                        for (resource,extra,multiplier) in super::rogue_5_mechanics::random_item_multipliers(pkg,detail,current,player,id,seed as i64) {
                            pushes.extend(grant.give(state,player,current,&resource,extra)?);
                            pushes.push(super::push::message("rlv2ItemRandMultiply",json!({"id":resource,"mult":multiplier})));
                        }
                    }
                }
            }
            if count > 0 && theme != super::rogue_4_mechanics::THEME {
                let mut troop = current
                    .get("troop")
                    .cloned()
                    .unwrap_or_else(|| json!({ "chars": {} }));
                super::training_effects::apply_band(state, pkg, theme, id, &mut troop)?;
                current["troop"] = troop;
            }
        }
        "SCRAP" if theme == "rogue_6" => {
            for _ in 0..count.max(0) {
                pushes.extend(scrap::gain(state, pkg, current, id, now)?);
            }
        }
        "MAX_WEIGHT" if theme == "rogue_6" => {
            pushes.extend(scrap::adjust_limit(current, count)?);
        }
        "FEATURE" if theme == "rogue_5" && id == "rogue_5_relic_spband_1" && count > 0 => {
            if !has_relic(current, id) {
                let slot = next_slot_index(current["inventory"]["relic"].object_entries().map(|(key,_)| key),"r_",0);
                add_inventory_relic(current, id, now);
                let occurrence = acquisition_key(state,&slot,id)?;
                super::portal::apply_sky_acquisition(state,pkg,current,player,id,&occurrence)?;
            }
        }
        "SPECIAL_ZONE_AP" if theme == "rogue_5" => {
            if !super::portal::change_sky_ap(current, player, count)? {
                consumable_add(current, id, count);
            }
        }
        "SPECIAL_ZONE_AP" if theme == "rogue_6" => {
            let remaining = current["module"]["gridZone"]["stepRemain"].i64_or_zero();
            current["module"]["gridZone"]["stepRemain"] =
                json!(remaining.saturating_add(count).max(0));
        }
        "LOCKED_TREASURE" => {
            // No published result means no debit and no accepted empty receipt.
            let relic_id = actual.filter(|id| matches!(roguelike_item_type(pkg,detail,id).as_deref(),Some("RELIC"|"LEGACY")))
                .or_bad_request("当前秘匣没有已生成的藏品")?;
            {
                let quote=locked_chest_quote(detail,theme)?;
                quote.pay_parts(player,current)?;
                let count=quote.costs.values().copied().next().expect("chest quote contains one key cost");
                if theme == "rogue_2" {
                    super::monthly::note_item_use(state, pkg, &current["game"], "KEY_POINT", count)?;
                }
                super::rogue_2_modes::progress(pkg,current,player,"ITEM_COST","KEY_POINT",count);
                pushes.extend(grant.give(state,player,current,relic_id,1)?);
            }
        }
        "CUSTOM_TICKET" => {
            use super::recruit::TicketEffect;
            match super::recruit::custom_ticket_effect(pkg, detail, id) {
                Some(TicketEffect::Cure) => {
                    if count > 0 && !super::rogue_2_combat::purify_candidates(current).is_empty() {
                        super::recruit::gain_ticket_from(state, pkg, player, current, id, now, source.ticket())?;
                    }
                }
                Some(TicketEffect::Candle) => {
                    for _ in 0..count {
                        super::recruit::gain_ticket_from(state, pkg, player, current, id, now, source.ticket())?;
                    }
                }
                None => return Err(RuleError::bad_request("当前原包缺少该特殊招募券的可用类型")),
            }
        }
        "RECRUIT_TICKET" | "UPGRADE_TICKET" => {
            for _ in 0..count {
                super::recruit::gain_ticket_from(state, pkg, player, current, id, now, source.ticket())?;
            }
        }
        "VISION" if theme == "rogue_3" => {
            current["player"] = player.clone();
            super::rogue_3_chaos::change_vision(current, pkg, count);
            super::rogue_3_modes::record_vision(state, current)?;
            *player = current["player"].clone();
        }
        "CHAOS" | "CHAOS_PURIFY" | "CHAOS_LEVEL" if theme == "rogue_3" => {
            let before = current["module"]["chaos"]["value"].i64_or_zero();
            match kind.as_str() {
                "CHAOS" => super::rogue_3_chaos::change(current, pkg, count),
                "CHAOS_PURIFY" => super::rogue_3_chaos::change(current, pkg, count.saturating_neg()),
                _ => super::rogue_3_chaos::change_level(current, pkg, count),
            }
            super::rogue_3_chaos::growth_reward(state, pkg, current, player, before);
            super::rogue_3_chaos::record_changes(state, pkg, current, now)?;
        }
        "TOTEM" if theme == "rogue_3" => {
            for _ in 0..count.max(0) {
                gain_rogue_3_totem(state, pkg, current, id, now)?;
            }
        }
        "FRAGMENT" if theme == super::rogue_4_mechanics::THEME => {
            for _ in 0..count.max(0) {
                super::rogue_4_mechanics::add_fragment(state, pkg, current, id, now)?;
            }
        }
        "ACTIVE_TOOL" if theme == "rogue_1" && count > 0 => {
            add_active_tool(current, id, now);
            super::rogue_1_battle::record_collection(state, "activeTool", "activeToolsList", id)?;
            run_counter_add(state, &["activeTools"], 1);
        }
        "ACTIVE_TOOL" if matches!(theme, "rogue_3" | "rogue_4" | "rogue_5") && count > 0 => {
            add_active_tool(current, id, now);
            if theme == "rogue_3" {
                super::monthly::note_inventory_gain(state, pkg, &current["game"], "ACTIVE_TOOL", 1)?;
            }
            if theme == "rogue_5" {
                run_counter_add(state, &["activeTools"], 1);
            } else {
                super::collection::gain_item(state, pkg, now, "ACTIVE_TOOL")?;
            }
            // 这两个主题将战术道具收录在收藏品图鉴，旧道具被替换后仍须结算。
            if matches!(theme, "rogue_4" | "rogue_5") && current["game"]["mode"] == "NORMAL"
                && detail.table("ArchiveComp").and_then(|arc| arc.table("Relic"))
                    .is_some_and(|arc| arc.dict_record("Relic", id).is_some())
            {
                if theme == "rogue_4" {
                    run_counter_add(state, &["sarkaz", "relics", id], 1);
                } else {
                    run_counter_add(state, &["archive", "relic", id], 1);
                }
            }
        }
        "MAX_WEIGHT" if theme == super::rogue_4_mechanics::THEME => {
            super::rogue_4_mechanics::limit_bonus(current, count);
        }
        "ABSTRACT_DISASTER" if theme == super::rogue_4_mechanics::THEME => {
            pushes.extend(super::rogue_4_era::clear(state, pkg, current)?);
        }
        "ACTIVE_TOOL" if theme == "rogue_2" && count > 0 => {
            add_active_tool(current, id, now);
            super::monthly::note_inventory_gain(state, pkg, &current["game"], "ACTIVE_TOOL", 1)?;
            super::rogue_2_progress::note_collectible(state, id)?;
        }
        "ACTIVE_TOOL" if theme == "rogue_6" && count > 0 => {
            add_active_tool(current, id, now);
            super::settle::record_scored_items(state,1)?;
            super::rogue_6_relic_archive::mark_attained(state, pkg, current, id, now)?;
            count_exploration_item(state, theme, 1);
            run_counter_add(state, &["activeTools"], 1);
        }
        "EXPLORE_TOOL" if theme == "rogue_3" && count > 0 => {
            super::rogue_3_modes::gain_tool(state, current, id, count, now)?;
            super::settle::record_scored_items(state,1)?;
        }
        "EXPLORE_TOOL" if theme == "rogue_6" && count > 0 => {
            add_explore_tool(current, id, count, now);
            super::settle::record_scored_items(state,count)?;
            count_exploration_item(state, theme, count);
        }
        "COPPER" if theme == "rogue_5" && count > 0 => {
            for _ in 0..count {
                super::rogue_5_copper::offer_coin(state, pkg, current, player, id, now)?;
            }
        }
        "WRATH" if theme == "rogue_5" && count > 0 => {
            super::rogue_5_copper::gain_wrath(state, pkg, current, id)?;
        }
        "STASH_RECRUIT_LIMIT" if theme == "rogue_5" => {
            if count != 0 {
                super::training_effects::adjust_stash(detail, &mut current["inventory"], count)?;
            }
        }
        "KEY_POINT" | "ACTIVE_TOOL" | "FRAGMENT" | "TOTEM_EFFECT" | "SCRAP"
        | "COPPER" | "COPPER_BUFF" | "COPPER_DRAW_NUM" | "DIVINATION_KIT" | "EXPLORE_TOOL"
        | "MAX_WEIGHT" => {
            consumable_add(current, id, count);
        }
        "DICE_POINT" => {
            // module 与 buff 也是 current 的兄弟节点（官方存档形状）。
            if let Some(dice) = current
                .get_mut("module")
                .and_then(|m| m.get_mut("dice"))
                .and_then(Value::as_object_mut)
            {
                let cur = dice.field_i64("count").unwrap_or(0);
                dice.insert("count".into(), json!((cur + count).max(0)));
            }
        }
        "SAN_POINT" if theme == "rogue_2" => super::rogue_2_combat::add_light(current, count),
        "PILL" | "BIGPILL" if theme == "rogue_2" && count > 0 => {
            super::rogue_2_combat::evolve(current, kind == "BIGPILL", now);
        }
        "CAPSULE" => {
            if !id.is_empty() {
                if let Some(buff) = current.get_mut("buff").and_then(Value::as_object_mut) {
                    let mut capsule = json!({ "id": id, "ts": now, "active": false });
                    if theme == "rogue_1" && count > 0 {
                        let id = actual.unwrap_or(id);
                        let number = super::rogue_1_battle::record_collection(state, "capsule", "capsules", id)?;
                        capsule["id"] = json!(id);
                        capsule["ei"] = json!(number);
                    }
                    buff.insert("capsule".into(), capsule);
                    if count > 0 {
                        super::collection::gain_item(state, pkg, now, "CAPSULE")?;
                        super::settle::record_step_gain(state,player,actual.unwrap_or(id),"CAPSULE",1)?;
                    }
                }
            }
        }
        "BP_POINT" => {
            let path = ["rlv2", "outer", theme, "bp", "point"];
            let cur = state.get_i64_or_zero(&path);
            let cap = sample_cap(pkg, theme, now).unwrap_or(i64::MAX);
            state.set_i64(&path, cur.saturating_add(count).min(cap).max(cur))?;
        }
        "NONE" | "BAND" | "GROW_POINT" | "RL_BP" | "RL_GP" => {}
        _ => consumable_add(current, id, count),
    }
    if !matches!(kind.as_str(), "RELIC" | "LEGACY" | "NONE" | "BAND" | "GROW_POINT" | "RL_BP" | "RL_GP") {
        let applied = before.zip(measure(player,current)).map_or(count, |(old,new)|new.saturating_sub(old));
        source.record_challenge(pkg,current,player,&kind,applied);
        if before.is_some() && count>0 && matches!(kind.as_str(),"GOLD"|"HP"|"HPMAX"|"SHIELD"|"POPULATION"|"SQUAD_CAPACITY"
            |"RECRUIT_TICKET"|"UPGRADE_TICKET"|"VISION"|"CHAOS_PURIFY"|"TOTEM") {
            super::settle::record_step_gain(state,player,id,&kind,applied.max(0))?;
        }
    }
    if rogue_1_exploring {
        super::rogue_1_opening::refresh_mission(state, pkg, player);
    }
    if theme == "rogue_2" && matches!(kind.as_str(), "RELIC" | "CAPSULE") {
        super::rogue_2_progress::note_symbols(state, current)?;
    }
    Ok(pushes)
}
