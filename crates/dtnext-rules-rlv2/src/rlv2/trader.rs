use dtnext_rules_core::prelude::*;
use super::economy::{ResourceQuote, SpendKind, credit_gold};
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
struct BankTerms {
    rogue_1_open_chance: f64, rogue_1_stop_chance: f64, rogue_1_withdraw_fees: Vec<i64>,
    withdraw_fee_cap: i64, rogue_4_base_limit: i64, rogue_4_upgraded_limit: i64,
    rogue_4_fee_cap: i64, rogue_4_upgraded_fee_cap: i64,
    rogue_1_reward_items: std::collections::BTreeMap<String, String>,
}

fn local_terms(pkg: &Package) -> RuleResult<&'static BankTerms> {
    if !pkg.allows_custom_rlv2_rules() {
        return Err(RuleError::bad_request("原包没有本项银行费率或发生率；未扣除资产"));
    }
    local_terms_data()
}
pub(in crate::rlv2) fn validate_catalog() -> RuleResult {
    local_terms_data().map(|_| ())
}

fn local_terms_data() -> RuleResult<&'static BankTerms> {
    static DATA: std::sync::OnceLock<RuleResult<BankTerms>> = std::sync::OnceLock::new();
    DATA.get_or_init(|| {
        let data: BankTerms = serde_json::from_value(crate::rlv2::catalog::table("bankTerms").clone())
            .map_err(|e| RuleError::internal(format!("data/rlv2.json: bankTerms: {e}")))?;
        RuleError::internal_if(!(0.0..=1.0).contains(&data.rogue_1_open_chance)
            || !(0.0..=1.0).contains(&data.rogue_1_stop_chance) || data.rogue_1_withdraw_fees.is_empty()
            || data.rogue_1_withdraw_fees.iter().any(|fee| *fee < 1) || data.withdraw_fee_cap < 1
            || data.rogue_4_base_limit < 1 || data.rogue_4_upgraded_limit < 1 || data.rogue_4_fee_cap < 1
            || data.rogue_4_upgraded_fee_cap < 1, "data/rlv2.json: bankTerms 有无效概率、费率或上限")?;
        Ok(data)
    }).as_ref().map_err(Clone::clone)
}

pub(super) fn has_bank_effect(
    pkg: &Package, detail: &Record<'_>, kind: &str, earned: impl Fn(&str) -> bool,
) -> bool {
    detail.records("BankRewards").any(|row| bank_reward_type(pkg, &row) == Some(kind)
        && bank_reward_field_str(&row, "RewardId", "rewardId").is_some_and(&earned))
}

pub(super) fn bank_capacity(detail: &Record<'_>) -> RuleResult<i64> {
    detail.table("GameConst")
        .and_then(|row| row.i64("BankMaxGold"))
        .filter(|&capacity| capacity > 0).or_internal("集成战略 GameConst.BankMaxGold 缺失或无效")
}

pub(super) fn credit_bank_bonus(outer: &mut Value, detail: &Record<'_>, bonus: i64) -> RuleResult {
    if bonus == 0 {
        return Ok(());
    }
    let cap = bank_capacity(detail)?;
    let bank = &mut outer["bank"];
    let current = bank["current"].i64_or_zero();
    let after = current.saturating_add(bonus).min(cap).max(current);
    let record = bank["record"].i64_or_zero();
    bank["current"] = json!(after);
    bank["record"] = json!(record.max(after));
    Ok(())
}

pub(super) fn open_rogue_1_bank(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    detail: &Record<'_>,
    shop: &mut Value,
    now: i64,
    event_index: i64,
) -> RuleResult {
    if !matches!(current["game"]["mode"].as_str(), Some("NORMAL" | "HARD" | "EASY")) {
        return Ok(());
    }
    let mut bank = load_bank(state, "rogue_1");
    let mut rng = SeededRng::new(seed(now, "rogue_1", &format!("bank-open|{event_index}")));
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

fn bank_shop(theme: &str, current: &Value, permission: &str) -> RuleResult<Option<(Value, Value)>> {
    let mode = current["game"]["mode"].as_str();
    if mode == Some("MONTH_TEAM")
        || (matches!(theme, "rogue_1" | "rogue_2" | "rogue_3") && mode == Some("CHALLENGE"))
        || (theme == super::rogue_4_mechanics::THEME && mode != Some("NORMAL"))
        || super::shop::investment_suspended(theme, current)
    {
        return Ok(None);
    }
    let player = common::player_from_current(current)?;
    let pending = common::pending_slice(&player);
    if pending_has_battle(pending) || find_shop_event(pending) != Some(0) {
        return Ok(None);
    }
    let shop = shop_content(&pending[0]).or_bad_request("商店事件内容缺失")?;
    if (theme == "rogue_6" && shop["hasBoss"] == false)
        || shop["bank"]["open"] != true
        || shop["bank"][permission] != true
    {
        return Ok(None);
    }
    Ok(Some((player, shop)))
}

pub fn bank_put(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<bool> {
    RunTxn::decide(state, |candidate| {
        let changed=bank_put_inner(candidate,pkg,now)?;
        Ok(if changed {Decision::Commit(true)} else {Decision::Unchanged(false)})
    })
}

fn bank_put_inner(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<bool> {
    let theme = common::require_theme(state)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    let (mut player, mut shop) = some_or!(bank_shop(&theme, &current, "canPut")?, return Ok(false));
    let quote=ResourceQuote::single(SpendKind::Gold,1)?;
    if !quote.can_pay_parts(&player,&current) { return Ok(false); }

    let mut bank = load_bank(state, &theme);
    let bank_max = bank_capacity(&detail)?;
    let deposited = bank.field_i64("current").unwrap_or(0);
    if deposited >= bank_max {
        return Ok(false);
    }
    let next_current = deposited + 1;
    let total_put = bank.field_i64("totalPut").unwrap_or(0) + 1;
    let record = bank.field_i64("record")
        .unwrap_or(0)
        .max(next_current);
    bank["show"] = json!(true);
    bank["current"] = json!(next_current);
    bank["totalPut"] = json!(total_put);
    bank["record"] = json!(record);
    let mut rewards = match bank["reward"].take() {
        Value::Object(rewards) => rewards,
        _ => Default::default(),
    };

    let rogue_1 = theme == "rogue_1";
    let mut can_withdraw = has_bank_effect(pkg, &detail, "UNLOCK_WITHDRAW", |id| rewards.contains_key(id));
    let mut can_battle = !rogue_1 && has_bank_effect(pkg, &detail, "UNLOCK_SHOP_BATTLE", |id| rewards.contains_key(id));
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
            let archive_unlock = matches!(theme.as_str(), "rogue_2" | "rogue_6");
            let use_record = match theme.as_str() {
                "rogue_5" => false,
                "rogue_6" => reward_type == Some("UNLOCK_ITEM"),
                _ => true,
            };
            let progress = if use_record { record } else { total_put };
            if progress < threshold {
                continue;
            }
            rewards.insert(reward_id.to_owned(), json!(1));
            match reward_type {
                Some("UNLOCK_WITHDRAW") => can_withdraw = true,
                Some("UNLOCK_SHOP_BATTLE") => can_battle = true,
                Some("UNLOCK_ITEM") if !archive_unlock => {
                    let desc = bank_reward_field_str(&row, "Desc", "desc").unwrap_or_default();
                    let named = [('【','】'), ('「','」'), ('“','”')].iter().find_map(|&(l, r)| {
                        let (_, rest) = desc.split_once(l)?;
                        let (name, tail) = rest.split_once(r)?;
                        (!tail.contains(l)).then(|| item_id_by_name(&detail, name)).flatten()
                    });
                    let id = named.or_else(|| {
                        if !rogue_1 || !pkg.allows_custom_rlv2_rules() { return None; }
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
    if theme == "rogue_2" {
        super::rogue_2_commission::gold_spent(&mut player, 1);
    }
    if let Some(status) = player.get_mut("status").and_then(Value::as_object_mut) {
        let put = status.field_i64("bankPut").unwrap_or(0);
        status.insert("bankPut".into(), json!(put + 1));
    }
    let mut broken = false;
    if rogue_1 {
        let event_index = player["pending"][0]["index"].str_or_empty();
        let mut rng = SeededRng::new(seed(now, &theme, &format!("bank-put|{event_index}|{total_put}")));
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
    bank_view["canWithdraw"] = json!(can_withdraw && (theme == "rogue_2" || limit <= 0 || withdrawn < limit));
    shop["canBattle"] = json!(can_battle);
    replace_shop_content(&mut player["pending"][0], shop);
    state.save_part("player", player)?;
    state.set_value(&["rlv2", "outer", theme.as_str(), "bank"], bank)?;
    if theme == "rogue_6" {
        super::rogue_6_relic_archive::sync(state, pkg, now)?;
    }
    if theme == "rogue_2" {
        let path = &["rlv2", "outer", theme.as_str()];
        let mut outer = state.get(path).unwrap_or_default();
        super::rogue_2_archive::project(state, pkg, &detail, &mut outer, now);
        state.set_value(path, outer)?;
    }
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

fn bank_withdraw_fee(terms: &BankTerms, theme: &str, n: i64, bank_draw_limit: i64) -> i64 {
    let n = n.max(1);
    if theme == "rogue_1" {
        let steps = &terms.rogue_1_withdraw_fees;
        return steps[(n as usize).min(steps.len()) - 1];
    }
    if theme == "rogue_3" { n } else if bank_draw_limit > 0 { n.min(terms.withdraw_fee_cap) } else { 1 }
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
    let (mut player, mut shop) = some_or!(bank_shop(&theme, &current, "canWithdraw")?, return Ok(false));
    let mut bank = load_bank(state, &theme);
    let current_bank = bank["current"].i64_or_zero();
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
    let rogue_4 = theme == super::rogue_4_mechanics::THEME;
    let withdraw_before = shop["bank"]["withdraw"].i64_or_zero();
    let bank_draw_limit = detail
        .table("GameConst")
        .and_then(|consts| consts.i64("BankDrawLimit"))
        .unwrap_or(0)
        .max(0);
    let withdraw_limit = if rogue_4 {
        rogue_4_withdraw_limit(pkg, &detail, &current)?
    } else {
        shop["bank"]["withdrawLimit"].as_i64()
            .unwrap_or(bank_draw_limit)
    };
    let terms = (!exchange).then(|| local_terms(pkg)).transpose()?;
    let rogue_4_fee_upgrade = rogue_4 && super::rogue_4_upgrade::unlocked(&current, "BATTLE_SHOP", "node_update_10");
    let fee = |draw_number: i64| {
        let terms = terms.expect("exchange withdrawals do not call the fee-add calculation");
        if rogue_4 {
            let cap = if rogue_4_fee_upgrade {
                terms.rogue_4_upgraded_fee_cap
            } else { terms.rogue_4_fee_cap };
            draw_number.clamp(1, cap)
        } else {
            bank_withdraw_fee(terms, &theme, draw_number, bank_draw_limit)
        }
    };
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
    let mission_before = (theme == "rogue_2").then(|| super::rogue_2_commission::resource(&player, &current)).flatten();
    let mut quote=ResourceQuote::single(SpendKind::BankGold,total_spent)?;
    if let Some(key)=exchange_cost { quote.add(SpendKind::Consumable(key.to_owned()),1)?; }
    quote.pay_bank_parts(&mut player,&mut current,&mut bank)?;
    bank["show"] = json!(true);
    if theme == "rogue_2" {
        super::rogue_2_commission::resources(&mut player, &current, mission_before);
    }
    let gain = if theme == "rogue_5" {
        super::rogue_5_copper::gain_count(pkg, &current, "rogue_5_gold", taken)
    } else {
        taken
    };
    credit_gold(state,&mut player,&theme,gain,true);
    let withdraw_after = withdraw_before + taken;
    let bank_view = &mut shop["bank"];
    bank_view["withdraw"] = json!(withdraw_after);
    let next_cost = if exchange { withdraw_after.max(1) } else { fee(withdraw_after + 1) };
    bank_view["cost"] = json!(next_cost);
    if !exchange && withdraw_limit > 0 && withdraw_after >= withdraw_limit {
        bank_view["canWithdraw"] = json!(false);
    }
    if theme != "rogue_1" || crate::ext::ext_get_i64(state, ROGUE_1_BANK_BROKEN) != Some(1) {
        bank_view["canPut"] = json!(true);
    }
    if rogue_4 {
        bank_view["withdrawLimit"] = json!(withdraw_limit);
    }
    replace_shop_content(&mut player["pending"][0], shop);
    state.save_part("player", player)?;
    state.set_value(&["rlv2", "outer", theme.as_str(), "bank"], bank)?;
    if exchange {
        state.save_part("inventory", &current["inventory"])?;
    }
    run_counter_add(state, &["bankWithdraw"], taken);
    if theme == "rogue_5" {
        super::rogue_5_progress::update_challenge(state, pkg)?;
    }
    Ok(true)
}

/// 驮兽离队奖励在进层时已入包，确认只清除展示标记。
pub fn confirm_trader_return(state: &mut PlayerState) -> RuleResult<bool> {
    if common::require_theme(state)? != super::rogue_4_mechanics::THEME {
        return Ok(false);
    }
    state.remove_value_with_delta(&["rlv2", "current", "player", "traderReturn"])
        .map_err(Into::into)
}
