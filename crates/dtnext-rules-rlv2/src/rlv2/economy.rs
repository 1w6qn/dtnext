mod rewards;
pub(in crate::rlv2) use rewards::{draw_small_gift, newest_relic_slot};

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

#[derive(Clone, Copy)]
enum GrantOrigin {
    Standard,
    LevelUp,
    PostedBattle,
    Effect,
}

#[derive(Clone, Copy)]
pub(super) struct RunRewards<'a> {
    pkg: &'a crate::Context<'a>,
    theme: &'a str,
    detail: &'a Record<'a>,
    now: i64,
    origin: GrantOrigin,
}

impl<'a> RunRewards<'a> {
    pub(super) fn new(pkg: &'a crate::Context<'a>, theme: &'a str, detail: &'a Record<'a>, now: i64) -> Self {
        Self { pkg, theme, detail, now, origin: GrantOrigin::Standard }
    }

    pub(super) fn from_effect(self) -> Self {
        Self { origin: GrantOrigin::Effect, ..self }
    }

    pub(super) fn from_level_up(self) -> Self {
        Self { origin: GrantOrigin::LevelUp, ..self }
    }

    pub(super) fn from_posted_battle(self) -> Self {
        Self { origin: GrantOrigin::PostedBattle, ..self }
    }

    pub(super) fn item(
        self,
        state: &mut PlayerState,
        player: &mut Value,
        current: &mut Value,
        item: &Value,
    ) -> RuleResult<Vec<Value>> {
        rewards::grant(
            self,
            state,
            player,
            current,
            item.field_str("id").unwrap_or(""),
            item.field_i64("count").unwrap_or(1),
            item.field_str("_actual_id"),
        )
    }

    pub(super) fn give(
        self,
        state: &mut PlayerState,
        player: &mut Value,
        current: &mut Value,
        id: &str,
        count: i64,
    ) -> RuleResult<Vec<Value>> {
        rewards::grant(self, state, player, current, id, count, None)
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
