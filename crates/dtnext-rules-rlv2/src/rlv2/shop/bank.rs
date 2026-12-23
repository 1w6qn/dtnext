use super::{current, resource, runtime, save};
use dtnext_rules_core::prelude::*;

fn unlocked(bank: &Value, r: Record<'_>) -> bool {
    bank["reward"][r.str("RewardId").unwrap_or_default()].i64_or_zero() > 0
}

fn balance(s: &mut PlayerState, theme: &str) -> RuleResult<Value> {
    s.get(&["rlv2", "outer", theme, "bank"])
        .or_internal("缺少投资系统")
}

pub(super) fn open(
    s: &mut PlayerState,
    d: Record<'_>,
    theme: &str,
) -> RuleResult<(Value, usize, bool)> {
    let mut bank = balance(s, theme)?;
    let constants = d.table("GameConst").or_internal("缺少银行配置")?;
    let limit = constants.i64("BankMaxGold").or_internal("缺少投资上限")?;
    let mut extra = 0;
    let mut withdraw = false;
    let mut attack = false;
    for r in d.records("BankRewards").filter(|r| unlocked(&bank, *r)) {
        match r.i64_or_zero("RewardType") {
            2 => extra += 1,
            3 => withdraw = true,
            4 => attack = true,
            _ => {}
        }
    }
    bank["show"] = json!(true);
    s.set_value(&["rlv2", "outer", theme, "bank"], &bank)?;
    let mut visit = json!({"open":true,"canPut":bank["current"].i64_or_zero()<limit,"canWithdraw":withdraw,
        "withdraw":0,"cost":i64::from(theme!="rogue_2")});
    if let Some(n) = constants.i64("BankDrawLimit").filter(|&n| n > 0) {
        visit["withdrawLimit"] = json!(if theme == "rogue_4" && super::sarkaz_level(s) >= 3 {
            20
        } else {
            n
        });
    }
    Ok((visit, extra, attack))
}

pub fn bank_put(s: &mut PlayerState, p: &Package, _now: i64) -> RuleResult<bool> {
    let (id, mut shop) = current(s)?;
    RuleError::reject_if(
        shop["bank"]["open"] != true || shop["bank"]["canPut"] != true,
        "当前无法投资",
    )?;
    let theme = runtime::theme(s)?;
    let d = resource::detail(s, p)?;
    let config = d.table("GameConst").or_internal("缺少银行配置")?;
    let max = config.i64("BankMaxGold").or_internal("缺少投资上限")?;
    let mut bank = balance(s, &theme)?;
    let current = bank["current"].i64_or_zero() + 1;
    RuleError::reject_if(current > max, "达到投资上限")?;
    resource::pay(
        s,
        p,
        config
            .nonempty_str("GoldItemId")
            .or_internal("缺少投资货币")?,
        1,
    )?;
    let total = bank["totalPut"].i64_or_zero() + 1;
    let record = bank["record"].i64_or_zero().max(current);
    bank["current"] = json!(current);
    bank["record"] = json!(record);
    bank["totalPut"] = json!(total);
    let score = if config.i64_or_zero("BankRewardCountType") == 1 {
        total
    } else {
        record
    };
    for reward in d.records("BankRewards") {
        if score
            < reward
                .i64("UnlockGoldCnt")
                .or_internal("缺少投资奖励门槛")?
            || unlocked(&bank, reward)
        {
            continue;
        }
        let key = reward
            .nonempty_str("RewardId")
            .or_internal("缺少投资奖励编号")?;
        bank["reward"][key] = json!(1);
        match reward.i64_or_zero("RewardType") {
            3 => shop["bank"]["canWithdraw"] = json!(true),
            4 => shop["canBattle"] = json!(true),
            _ => {}
        }
    }
    s.set_value(&["rlv2", "outer", &theme, "bank"], bank)?;
    let path = &["rlv2", "current", "player", "status", "bankPut"];
    let amount = s.get_i64_or_zero(path) + 1;
    s.set_i64(path, amount)?;
    resource::fact(s, "bankPut", None, 1)?;
    shop["bank"]["canPut"] = json!(current < max);
    save(s, &id, &shop)?;
    Ok(true)
}

pub fn bank_withdraw(s: &mut PlayerState, p: &Package, count: Option<i64>) -> RuleResult<bool> {
    let (id, mut shop) = current(s)?;
    let theme = runtime::theme(s)?;
    let config = resource::detail(s, p)?
        .table("GameConst")
        .or_internal("缺少银行配置")?;
    let mut outer = balance(s, &theme)?;
    let exchange = shop["withdrawMethod"] == "exchange";
    let bank = &mut shop["bank"];
    RuleError::reject_if(
        bank["open"] != true || bank["canWithdraw"] != true,
        "当前无法提款",
    )?;
    let balance = outer["current"].i64_or_zero();
    let unit = config.i64_or_zero("BankDrawCount");
    let n = count.unwrap_or(if exchange { unit.min(balance) } else { 1 });
    let cap = if theme == "rogue_4" && super::sarkaz_level(s) >= 5 {
        7
    } else {
        12
    };
    let limit = bank.field_i64("withdrawLimit").unwrap_or(i64::MAX);
    let previous = bank["withdraw"].i64_or_zero();
    RuleError::reject_if(n < 1 || n > balance || n > limit - previous, "提款超过限制")?;
    let (withdrawn, debit) = if exchange {
        RuleError::reject_if(n > unit, "超过单次兑换上限")?;
        resource::pay(
            s,
            p,
            config
                .nonempty_str("BankCostId")
                .or_internal("缺少提款消耗")?,
            1,
        )?;
        (n, n)
    } else {
        let first = bank.field_i64("cost").or_internal("缺少提款费率")?;
        let debit = (0..n).map(|i| (first + i).min(cap)).sum::<i64>();
        RuleError::reject_if(debit > balance, "银行余额不足")?;
        (n, debit)
    };
    let total = previous + withdrawn;
    outer["current"] = json!(balance - debit);
    bank["withdraw"] = json!(total);
    bank["cost"] = json!(if exchange {
        total
    } else {
        (total + 1).min(cap)
    });
    bank["canWithdraw"] = json!(total < limit);
    bank["canPut"] = json!(true);
    s.set_value(&["rlv2", "outer", &theme, "bank"], outer)?;
    let gold = &["rlv2", "current", "player", "property", "gold"];
    let amount = s.get_i64_or_zero(gold) + withdrawn;
    s.set_i64(gold, amount)?;
    save(s, &id, &shop)?;
    Ok(true)
}
