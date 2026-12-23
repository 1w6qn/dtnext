use crate::rlv2::common::RunSection;
use dtnext_rules_core::prelude::*;
use super::economy::{ResourceQuote, SpendKind, credit_gold, policy};
use super::runtime::{Decision,RunTxn};
use super::*;

/// 内容包 BankRewards 的字段兼容读取（schema 为 PascalCase，旧包可能 camelCase）。
fn bank_reward_field_str<'a>(row: &Record<'a>, pascal: &str, camel: &str) -> Option<&'a str> {
    row.str(pascal).or_else(|| row.str(camel))
}

fn bank_reward_field_i64(row: &Record<'_>, pascal: &str, camel: &str) -> Option<i64> {
    row.i64(pascal).or_else(|| row.i64(camel))
}

const RLV2_BANK_REWARD_TYPE_ENUM: &str = "enum__Torappu_RoguelikeTopicBankRewardType";
const ROGUE_1_BANK_BROKEN: &[&str] = &["rlv2", "run", "bankBroken"];

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::rlv2) struct BankTerms {
    rogue_1_open_chance: f64, rogue_1_stop_chance: f64, rogue_1_withdraw_fees: Vec<i64>,
    withdraw_fee_cap: i64, rogue_4_base_limit: i64, rogue_4_upgraded_limit: i64,
    rogue_4_fee_cap: i64, rogue_4_upgraded_fee_cap: i64,
    rogue_1_reward_items: std::collections::BTreeMap<String, String>,
}


#[derive(Clone,Copy)]
pub(in crate::rlv2) struct BankRules {
    pub deferred_open: bool,
    pub keyed_exchange: bool,
    pub normal_only: bool,
    suspended_in_presets: bool,
    suspended_monthly: bool,
    forbid_challenge: bool,
    boss_must_be_present: bool,
    archive_unlock: bool,
    item_reward_high_water: bool,
    fee: WithdrawFee,
    deposit_hook: Option<fn(&mut Value,i64)>,
    saved_deposit: Option<fn(&mut PlayerState,&Package,&Record<'_>,&str,i64)->RuleResult>,
    before_grant: fn(&ResourceQuote,&mut Value,&mut Value,&mut Value)->RuleResult,
    convert_grant: fn(&Package,&Value,i64)->i64,
    after_grant: Option<fn(&mut PlayerState,&Package)->RuleResult>,
    pub limit_override: Option<fn(&Package,&Record<'_>,&Value)->RuleResult<i64>>,
    trader_return: bool,
}
#[derive(Clone,Copy)]
enum WithdrawFee { StepTable, Uncapped, NativeLimit, ResearchCap }

impl BankRules {
    pub(in crate::rlv2) fn suspended(self,mode:Option<&str>)->bool {
        (self.suspended_in_presets && matches!(mode,Some("MONTH_TEAM"|"CHALLENGE")))
            || (self.suspended_monthly && mode==Some("MONTH_TEAM"))
    }
    fn allowed(self,mode:Option<&str>)->bool {
        mode!=Some("MONTH_TEAM") && (!self.forbid_challenge || mode!=Some("CHALLENGE"))
            && (!self.normal_only || mode==Some("NORMAL")) && !self.suspended(mode)
    }
    pub(in crate::rlv2) fn visible_investment(self,mode:Option<&str>)->bool {
        !self.suspended(mode) && (!self.keyed_exchange || !matches!(mode,Some("MONTH_TEAM"|"CHALLENGE")))
    }
    fn quote_fee(self,terms:&BankTerms,current:&Value,n:i64,native_limit:i64)->i64 {
        let n=n.max(1);
        match self.fee {
            WithdrawFee::StepTable=>terms.rogue_1_withdraw_fees[(n as usize).min(terms.rogue_1_withdraw_fees.len())-1],
            WithdrawFee::Uncapped=>n,
            WithdrawFee::NativeLimit if native_limit>0=>n.min(terms.withdraw_fee_cap),
            WithdrawFee::NativeLimit=>1,
            WithdrawFee::ResearchCap=>{
                let upgraded=super::rogue_4_upgrade::unlocked(current,"BATTLE_SHOP","node_update_10");
                n.min(if upgraded {terms.rogue_4_upgraded_fee_cap} else {terms.rogue_4_fee_cap})
            }
        }
    }
}

fn pay_keyed_bank(quote:&ResourceQuote,player:&mut Value,current:&mut Value,bank:&mut Value)->RuleResult {
    let before=super::rogue_2_commission::resource(player,current);
    quote.pay_bank_parts(player,current,bank)?;
    super::rogue_2_commission::resources(player,current,before);
    Ok(())
}
fn archive_keyed_bank(state:&mut PlayerState,pkg:&Package,detail:&Record<'_>,theme:&str,now:i64)->RuleResult {
    let path=&["rlv2","outer",theme];
    let mut outer=state.get(path).unwrap_or_default();
    super::rogue_2_archive::project(state,pkg,detail,&mut outer,now);
    state.set_value(path,outer)?;
    Ok(())
}
const BASIC_BANK:BankRules=BankRules {
    deferred_open:false,keyed_exchange:false,normal_only:false,suspended_in_presets:false,suspended_monthly:false,
    forbid_challenge:false,boss_must_be_present:false,archive_unlock:false,
    item_reward_high_water:false,fee:WithdrawFee::NativeLimit,deposit_hook:None,saved_deposit:None,
    before_grant:ResourceQuote::pay_bank_parts,convert_grant:|_,_,n|n,after_grant:None,limit_override:None,
    trader_return:false,
};
pub(in crate::rlv2) const BANK_1:BankRules=BankRules {
    deferred_open:true,forbid_challenge:true,fee:WithdrawFee::StepTable,..BASIC_BANK
};
pub(in crate::rlv2) const BANK_2:BankRules=BankRules {
    keyed_exchange:true,forbid_challenge:true,archive_unlock:true,
    deposit_hook:Some(super::rogue_2_commission::gold_spent),saved_deposit:Some(archive_keyed_bank),
    before_grant:pay_keyed_bank,..BASIC_BANK
};
pub(in crate::rlv2) const BANK_3:BankRules=BankRules {
    forbid_challenge:true,fee:WithdrawFee::Uncapped,..BASIC_BANK
};
pub(in crate::rlv2) const BANK_4:BankRules=BankRules {
    normal_only:true,suspended_in_presets:true,fee:WithdrawFee::ResearchCap,
    limit_override:Some(rogue_4_withdraw_limit),trader_return:true,..BASIC_BANK
};
pub(in crate::rlv2) const BANK_5:BankRules=BankRules {
    suspended_in_presets:true,
    convert_grant:|pkg,current,n|super::rogue_5_copper::gain_count(pkg,current,"rogue_5_gold",n),
    after_grant:Some(super::rogue_5_progress::update_challenge),..BASIC_BANK
};
pub(in crate::rlv2) const BANK_6:BankRules=BankRules {
    suspended_monthly:true,boss_must_be_present:true,item_reward_high_water:true,
    archive_unlock:true,saved_deposit:Some(|state,pkg,_,_,now|super::rogue_6_relic_archive::sync(state,pkg,now)),
    ..BASIC_BANK
};

fn local_terms(pkg: &Package) -> RuleResult<&BankTerms> {
    if !pkg.allows_custom_rlv2_rules() {
        return Err(RuleError::bad_request("原包没有本项银行费率或发生率；未扣除资产"));
    }
    Ok(&crate::rlv2::catalog::loaded(pkg)?.bank)
}

pub(in crate::rlv2) fn decode_bank(row: &serde_json::Value) -> RuleResult<BankTerms> {
    let data: BankTerms = serde_json::from_value(row.clone())
        .map_err(|e| RuleError::internal(format!("data/rlv2.json: bankTerms: {e}")))?;
    RuleError::internal_if(!(0.0..=1.0).contains(&data.rogue_1_open_chance)
        || !(0.0..=1.0).contains(&data.rogue_1_stop_chance) || data.rogue_1_withdraw_fees.is_empty()
        || data.rogue_1_withdraw_fees.iter().any(|fee| *fee < 1) || data.withdraw_fee_cap < 1
        || data.rogue_4_base_limit < 1 || data.rogue_4_upgraded_limit < 1 || data.rogue_4_fee_cap < 1
        || data.rogue_4_upgraded_fee_cap < 1, "data/rlv2.json: bankTerms 有无效概率、费率或上限")?;
    Ok(data)
}


pub(super) fn has_bank_effect(
    pkg: &Package, detail: &Record<'_>, kind: &str, earned: impl Fn(&str) -> bool,
) -> bool {
    detail.records("BankRewards").any(|row| bank_reward_type(pkg, &row) == Some(kind)
        && bank_reward_field_str(&row, "RewardId", "rewardId").is_some_and(&earned))
}

pub(super) fn bank_stock_slots(
    pkg: &Package, detail: &Record<'_>, unlocked: impl Fn(&str) -> bool,
) -> usize {
    detail.records("BankRewards")
        .filter(|row| bank_reward_type(pkg, row) == Some("ADD_SHOP_POS"))
        .filter_map(|row| bank_reward_field_str(&row, "RewardId", "rewardId"))
        .filter(|id| unlocked(id))
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}

fn bank_progress_uses_total(pkg: &Package, detail: &Record<'_>) -> RuleResult<bool> {
    let constants = detail.table("GameConst").or_internal("原包缺少投资系统参数")?;
    let value = bank_reward_field_i64(&constants, "BankRewardCountType", "bankRewardCountType").unwrap_or(0);
    match pkg.enum_name("enum__Torappu_RoguelikeBankRewardCountType", value) {
        Some("HIGHEST_RECORD") => Ok(false),
        Some("TOTAL_SUM") => Ok(true),
        _ => Err(RuleError::bad_request("原包投资系统的累计方式无效；未扣除资产")),
    }
}

pub(super) fn bank_capacity(detail: &Record<'_>) -> RuleResult<i64> {
    detail.table("GameConst")
        .and_then(|row| row.i64("BankMaxGold"))
        .filter(|&capacity| capacity > 0).or_internal("集成战略 GameConst.BankMaxGold 缺失或无效")
}

/// Permanent balance, historical maximum and manual deposit count are three
/// different facts. Crediting the settlement bonus does not buy a milestone.
#[derive(Clone,Copy)]
enum BankCredit { Deposit, Settlement }
struct BankLedger { balance:i64, high_water:i64, total_put:i64 }
impl BankLedger {
    fn read(bank:&Value)->Self {
        Self{balance:bank["current"].i64_or_zero(),high_water:bank["record"].i64_or_zero(),total_put:bank["totalPut"].i64_or_zero()}
    }
    fn credit(&mut self,bank:&mut Value,amount:i64,cap:i64,source:BankCredit)->RuleResult<i64> {
        RuleError::reject_if(amount<0,"投资入账金额不能为负数")?;
        let applied=amount.min(cap.saturating_sub(self.balance).max(0));
        if applied==0 {return Ok(0);}
        self.balance=self.balance.checked_add(applied).or_internal("投资余额超出范围")?;
        self.high_water=self.high_water.max(self.balance);
        bank["current"]=json!(self.balance);
        bank["record"]=json!(self.high_water);
        if matches!(source,BankCredit::Deposit){
            self.total_put=self.total_put.checked_add(applied).or_internal("累计投资超出范围")?;
            bank["totalPut"]=json!(self.total_put);
            bank["show"]=json!(true);
        }
        Ok(applied)
    }
}

pub(super) fn credit_bank_bonus(outer: &mut Value, detail: &Record<'_>, bonus: i64) -> RuleResult {
    if bonus == 0 {
        return Ok(());
    }
    let cap = bank_capacity(detail)?;
    let bank = &mut outer["bank"];
    BankLedger::read(bank).credit(bank,bonus,cap,BankCredit::Settlement)?;
    Ok(())
}

pub(super) fn open_rogue_1_bank(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    detail: &Record<'_>,
    shop: &mut Value,
    _now: i64,
    event_index: i64,
) -> RuleResult {
    if !matches!(current["game"]["mode"].as_str(), Some("NORMAL" | "HARD" | "EASY")) {
        return Ok(());
    }
    let mut bank = load_bank(state, "rogue_1");
    let mut rng = SeededRng::new(super::shop::visit_draw(state,current,"rogue_1",event_index,0,"bank-open")?);
    let already_open = bank["show"].as_bool() == Some(true);
    if !already_open && !rng_chance(&mut rng, local_terms(pkg)?.rogue_1_open_chance) {
        return Ok(());
    }
    let max = bank_capacity(detail)?;
    if !already_open {
        bank["show"] = json!(true);
        state.set_value(&["rlv2", "outer", "rogue_1", "bank"], &bank)?;
    }
    shop["bank"]["open"] = json!(true);
    shop["bank"]["canPut"] = json!(crate::ext::ext_get_i64(state, ROGUE_1_BANK_BROKEN) != Some(1)
        && bank["current"].i64_or_zero() < max);
    shop["bank"]["canWithdraw"] = json!(has_bank_effect(pkg, detail, "UNLOCK_WITHDRAW", |id| bank["reward"][id].as_i64() == Some(1)));
    Ok(())
}

fn bank_reward_type<'a>(pkg: &'a Package, row: &Record<'a>) -> Option<&'a str> {
    bank_reward_field_str(row, "RewardType", "rewardType")
        .filter(|name| !name.is_empty())
        .or_else(|| {
            let schema = pkg.class(row.class_name())?;
            let key = ["RewardType", "rewardType"].into_iter().find(|key| schema.field(key)
                .is_some_and(|field| matches!(field.kind, dtnext_data::schema::Kind::Int(_))))?;
            // FlatBuffers omit zero-valued declared scalars; an absent schema field is not an enum zero.
            pkg.enum_name(RLV2_BANK_REWARD_TYPE_ENUM, row.i64(key).unwrap_or(0))
        })
}

/// 按显示名从 Items 查找物品 id（银行 UNLOCK_ITEM 的 desc 只有名称）。
fn item_id_by_name<'a>(detail: &Record<'a>, name: &str) -> Option<&'a str> {
    let mut ids = dtnext_data::record::key_values(detail.list("Items"))
        .filter(|(_, item)| item.str("Name") == Some(name))
        .map(|(id, _)| id);
    let id = ids.next()?;
    ids.next().is_none().then_some(id)
}

fn unlock_bank_relic(state: &mut PlayerState, theme: &str, id: &str) -> RuleResult {
    let path = ["rlv2", "outer", theme, "collect", "relic", id];
    if state.get(&path).and_then(|entry| entry["state"].as_i64()).unwrap_or(0) < 1 {
        state.set_value(&path, json!({"state": 1, "progress": null}))?;
    }
    Ok(())
}

fn load_bank(state: &mut PlayerState, theme: &str) -> Value {
    state
        .get(&["rlv2", "outer", theme, "bank"])
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({"show": false, "current": 0, "record": 0, "reward": {}, "totalPut": 0}))
}

fn bank_shop(theme: &str, current: &Value, permission: &str) -> RuleResult<Option<(Value, super::shop::ShopVisit)>> {
    let rules=policy::require(theme)?.bank;
    if !rules.allowed(current["game"]["mode"].as_str()) { return Ok(None); }
    let player = common::player_from_current(current)?;
    let Some(visit)=super::shop::ShopVisit::front(&player)? else {return Ok(None);};
    let shop=&visit.shelf;
    if (rules.boss_must_be_present && shop["hasBoss"] == false)
        || shop["bank"]["open"] != true
        || shop["bank"][permission] != true
    {
        return Ok(None);
    }
    Ok(Some((player, visit)))
}

#[derive(Clone, Copy)]
enum BankActivity { Put, Withdraw }

fn record_bank_step(
    state: &mut PlayerState, current: &Value, bank: &Value, activity: BankActivity, amount: i64,
) -> RuleResult {
    let Some(index) = super::ending_details::current_step(current) else { return Ok(()); };
    let index = index.to_string();
    let path = ["rlv2", "run", "steps", index.as_str(), "shop"];
    let mut step = crate::ext::ext_get(state, &path).unwrap_or_else(|| json!({}));
    let field = match activity { BankActivity::Put => "bankPut", BankActivity::Withdraw => "bankWithdraw" };
    let changed = step[field].i64_or_zero().checked_add(amount).or_internal("商店投资流水超出范围")?;
    step[field] = json!(changed);
    let posted = BankLedger::read(bank);
    step["bankCurrent"] = json!(posted.balance);
    step["bankRecord"] = json!(posted.high_water);
    crate::ext::ext_set(state, &path, step).map(|_| ())
}

fn save_bank_visit(state:&mut PlayerState,mut player:Value,id:super::runtime::pending::EventId,shop:Value,theme:&str,bank:Value)->RuleResult {
    let mut pending=super::runtime::pending::PendingQueue::from_player(&player);
    super::shop::save_visit_shelf(&mut pending,&id,shop)?;
    pending.install(&mut player);
    state.save_part(RunSection::Player,player)?;
    state.set_value(&["rlv2","outer",theme,"bank"],bank)?;
    Ok(())
}

pub fn bank_put(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<bool> {
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).decide(|candidate, pkg, now| {
        let changed=bank_put_inner(candidate,pkg,now)?;
        Ok(if changed {Decision::Commit(true)} else {Decision::Unchanged(false)})
    })
}

fn bank_put_inner(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<bool> {
    let theme = common::require_theme(state)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    let (mut player, visit) = some_or!(bank_shop(&theme, &current, "canPut")?, return Ok(false));
    let mut shop=visit.shelf;
    let quote=ResourceQuote::single(SpendKind::Gold,1)?;
    if !quote.can_pay_parts(&player,&current) { return Ok(false); }

    let mut bank = load_bank(state, &theme);
    let bank_max = bank_capacity(&detail)?;
    let mut account=BankLedger::read(&bank);
    if account.credit(&mut bank,1,bank_max,BankCredit::Deposit)?!=1 {return Ok(false);}
    let BankLedger{balance:next_current,high_water:record,total_put}=account;
    let mut rewards = match bank["reward"].take() {
        Value::Object(rewards) => rewards,
        _ => Default::default(),
    };

    let rules=policy::require(&theme)?.bank;
    let total_for_rewards = bank_progress_uses_total(pkg, &detail)?;
    let mut can_withdraw = has_bank_effect(pkg, &detail, "UNLOCK_WITHDRAW", |id| rewards.contains_key(id));
    let mut can_battle = !rules.deferred_open && has_bank_effect(pkg, &detail, "UNLOCK_SHOP_BATTLE", |id| rewards.contains_key(id));
    if let Some(rows) = detail.list("BankRewards") {
        for i in 0..rows.len() {
            let Some(row) = rows.table(i) else { continue };
            let Some(reward_id) = bank_reward_field_str(&row, "RewardId", "rewardId")
                .filter(|id| !id.is_empty() && !rewards.contains_key(*id))
            else {
                continue;
            };
            let threshold =
                bank_reward_field_i64(&row, "UnlockGoldCnt", "unlockGoldCnt").unwrap_or(i64::MAX);
            let reward_type = bank_reward_type(pkg, &row);
            // Blackstream counts ordinary reward unlocks cumulatively; its
            // Golden Chalice explicitly checks the highest bank balance.
            let progress = if total_for_rewards && !(rules.item_reward_high_water && reward_type == Some("UNLOCK_ITEM")) {
                total_put
            } else {
                record
            };
            if progress < threshold {
                continue;
            }
            rewards.insert(reward_id.to_owned(), json!(1));
            match reward_type {
                Some("UNLOCK_WITHDRAW") => can_withdraw = true,
                Some("UNLOCK_SHOP_BATTLE") => can_battle = true,
                Some("UNLOCK_ITEM") if !rules.archive_unlock => {
                    let desc = bank_reward_field_str(&row, "Desc", "desc").unwrap_or_default();
                    let named = [('【','】'), ('「','」'), ('“','”')].iter().find_map(|&(l, r)| {
                        let (_, rest) = desc.split_once(l)?;
                        let (name, tail) = rest.split_once(r)?;
                        (!tail.contains(l)).then(|| item_id_by_name(&detail, name)).flatten()
                    });
                    let id = named.or_else(|| {
                        if !rules.deferred_open || !pkg.allows_custom_rlv2_rules() { return None; }
                        local_terms(pkg).ok()?.rogue_1_reward_items.get(reward_id).map(String::as_str)
                            .filter(|id| detail.dict_record("Items", id).is_some())
                    }).or_bad_request("银行奖励未指定唯一可解锁的原包物品；未消耗投资")?;
                    unlock_bank_relic(state, &theme, id)?;
                }
                _ => {}
            }
        }
    }
    bank["reward"] = Value::Object(rewards);

    quote.pay_parts(&mut player,&mut current)?;
    if let Some(on_deposit)=rules.deposit_hook { on_deposit(&mut player,1); }
    if let Some(status) = player.get_mut("status").and_then(Value::as_object_mut) {
        let put = status.field_i64("bankPut").unwrap_or(0);
        status.insert("bankPut".into(), json!(put + 1));
    }
    let mut broken = false;
    if rules.deferred_open {
        let event=visit.id.as_str().strip_prefix("e_").and_then(|n|n.parse::<i64>().ok()).or_bad_request("商店事件编号缺失")?;
        let mut rng=SeededRng::new(super::shop::visit_draw(state,&current,&theme,event,total_put,"bank-stop")?);
        broken = rng_chance(&mut rng, local_terms(pkg)?.rogue_1_stop_chance);
        if broken {
            crate::ext::ext_set_i64(state, ROGUE_1_BANK_BROKEN, 1)?;
        }
    }
    let bank_view = &mut shop["bank"];
    bank_view["canPut"] = json!(next_current < bank_max && !broken);
    let limit = bank_view["withdrawLimit"].as_i64()
        .or_else(|| detail.table("GameConst").and_then(|row| row.i64("BankDrawLimit")))
        .unwrap_or(0);
    let withdrawn = bank_view["withdraw"].i64_or_zero();
    bank_view["canWithdraw"] = json!(can_withdraw && (rules.keyed_exchange || rules.limit_override.is_some() || limit <= 0 || withdrawn < limit));
    shop["canBattle"] = json!(can_battle);
    record_bank_step(state, &current, &bank, BankActivity::Put, 1)?;
    save_bank_visit(state,player,visit.id,shop,&theme,bank)?;
    if let Some(after_deposit)=rules.saved_deposit { after_deposit(state,pkg,&detail,&theme,now)?; }
    run_counter_add(state, &["bankPut"], 1);
    Ok(true)
}

pub(super) fn rogue_4_withdraw_limit(pkg: &Package, detail: &Record<'_>, current: &Value) -> RuleResult<i64> {
    if super::rogue_4_upgrade::unlocked(current, "BATTLE_SHOP", "node_update_8") {
        return Ok(local_terms(pkg)?.rogue_4_upgraded_limit);
    }
    if let Some(limit) = detail.table("GameConst")
        .and_then(|row| bank_reward_field_i64(&row, "BankDrawLimit", "bankDrawLimit"))
        .filter(|limit| *limit > 0) {
        return Ok(limit);
    }
    Ok(local_terms(pkg)?.rogue_4_base_limit)
}

/// `/rlv2/bankWithdraw`：fee_add 每次换 1 锭并扣除递增余额；exchange 按 count 一换一。
pub fn bank_withdraw(state: &mut PlayerState, pkg: &Package, count: Option<i64>) -> RuleResult<bool> {
    RunTxn::decide(state,|candidate|{
        let changed=bank_withdraw_inner(candidate,pkg,count)?;
        Ok(if changed {Decision::Commit(true)} else {Decision::Unchanged(false)})
    })
}

fn bank_withdraw_inner(state: &mut PlayerState, pkg: &Package, count: Option<i64>) -> RuleResult<bool> {
    let theme = common::require_theme(state)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    let (mut player, visit) = some_or!(bank_shop(&theme, &current, "canWithdraw")?, return Ok(false));
    let mut shop=visit.shelf;
    let mut bank = load_bank(state, &theme);
    let current_bank=BankLedger::read(&bank).balance;
    let requested = count.unwrap_or(1);
    if requested <= 0 || current_bank <= 0 {
        return Ok(false);
    }
    let exchange = shop["bank"]["withdrawMethod"]
        .as_str()
        .or_else(|| shop["withdrawMethod"].as_str()) == Some("exchange");
    let exchange_cost = if exchange {
        let constants = detail.table("GameConst");
        let limit = constants.as_ref()
            .and_then(|row| row.i64("BankDrawCount"))
            .filter(|n| *n > 0).or_internal("银行单次提取上限缺失")?;
        if requested > limit {
            return Ok(false);
        }
        let Some(key) = constants.and_then(|row| row.str("BankCostId")).filter(|id| !id.is_empty()) else {
            return Ok(false);
        };
        if !ResourceQuote::single(SpendKind::Consumable(key.to_owned()),1)?.can_pay_parts(&player,&current) {
            return Ok(false);
        }
        Some(key)
    } else {
        None
    };
    let rules=policy::require(&theme)?.bank;
    let withdraw_before = shop["bank"]["withdraw"].i64_or_zero();
    let bank_draw_limit = detail
        .table("GameConst")
        .and_then(|consts| consts.i64("BankDrawLimit"))
        .unwrap_or(0)
        .max(0);
    let withdraw_limit = if let Some(limit)=rules.limit_override {
        limit(pkg,&detail,&current)?
    } else {
        shop["bank"]["withdrawLimit"].as_i64()
            .unwrap_or(bank_draw_limit)
    };
    let terms = (!exchange).then(|| local_terms(pkg)).transpose()?;
    let fee=|index|rules.quote_fee(terms.expect("exchange withdrawals never compute a fee"),&current,index,bank_draw_limit);
    let (total_spent, taken) = if exchange {
        let taken = requested.min(current_bank);
        (taken, taken)
    } else {
        let remaining = if withdraw_limit > 0 {
            (withdraw_limit - withdraw_before).max(0)
        } else {
            requested
        };
        let loops = requested.min(remaining);
        let mut spent = 0i64;
        let mut got = 0i64;
        for k in 0..loops {
            let fee = fee(withdraw_before + k + 1);
            if current_bank - spent < fee {
                break;
            }
            spent += fee;
            got += 1;
        }
        (spent, got)
    };
    if taken <= 0 {
        return Ok(false);
    }
    let mut quote=ResourceQuote::single(SpendKind::BankGold,total_spent)?;
    if let Some(key) = exchange_cost { quote.add(SpendKind::Consumable(key.to_owned()), 1)?; }
    let key_before = exchange_cost.as_deref()
        .filter(|id| theme == "rogue_2" && roguelike_item_type(pkg, &detail, id).as_deref() == Some("KEY_POINT"))
        .map(|id| (id, current["inventory"]["consumable"][id].i64_or_zero()));
    let withdraw_after=withdraw_before+taken;
    let next_cost=if exchange {withdraw_after.max(1)} else {fee(withdraw_after+1)};
    (rules.before_grant)(&quote,&mut player,&mut current,&mut bank)?;
    if let Some((id, before)) = key_before {
        let paid = before.saturating_sub(current["inventory"]["consumable"][id].i64_or_zero());
        if paid > 0 {
            super::monthly::note_item_use(state, pkg, &current["game"], "KEY_POINT", paid)?;
            super::rogue_2_modes::progress(pkg, &current, &mut player, "ITEM_COST", "KEY_POINT", paid);
        }
    }
    bank["show"] = json!(true);
    let gain=(rules.convert_grant)(pkg,&current,taken);
    credit_gold(state,&mut player,&theme,gain,true);
    let bank_view = &mut shop["bank"];
    bank_view["withdraw"] = json!(withdraw_after);
    bank_view["cost"] = json!(next_cost);
    if !exchange && rules.limit_override.is_none() && withdraw_limit > 0 && withdraw_after >= withdraw_limit {
        bank_view["canWithdraw"] = json!(false);
    }
    if !rules.deferred_open || crate::ext::ext_get_i64(state, ROGUE_1_BANK_BROKEN) != Some(1) {
        bank_view["canPut"] = json!(true);
    }
    if rules.limit_override.is_some() {
        bank_view["withdrawLimit"] = json!(withdraw_limit);
    }
    record_bank_step(state, &current, &bank, BankActivity::Withdraw, taken)?;
    save_bank_visit(state,player,visit.id,shop,&theme,bank)?;
    if exchange {
        state.save_part(RunSection::Inventory, &current["inventory"])?;
    }
    run_counter_add(state, &["bankWithdraw"], taken);
    if let Some(update)=rules.after_grant { update(state,pkg)?; }
    Ok(true)
}

/// 驮兽离队奖励在进层时已入包，确认只清除展示标记。
pub fn confirm_trader_return(state: &mut PlayerState) -> RuleResult<bool> {
    if !policy::require(&common::require_theme(state)?)?.bank.trader_return {
        return Ok(false);
    }
    state.remove_value_with_delta(&["rlv2", "current", "player", "traderReturn"])
        .map_err(Into::into)
}
