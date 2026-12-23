use super::{battle, effect, event, lifecycle, random, resource, runtime};
use crate::Context;
use dtnext_data::record::key_values;
use dtnext_rules_core::{ext, prelude::*, tables::RLV2_TABLE};
use std::collections::{BTreeMap, BTreeSet};

mod bank;
pub use bank::{bank_put, bank_withdraw};

fn sarkaz_level(s: &mut PlayerState) -> usize {
    s.get(&[
        "rlv2",
        "current",
        "module",
        "nodeUpgrade",
        "nodeTypeInfoMap",
        "BATTLE_SHOP",
        "upgradeList",
    ])
    .map_or(0, |v| v.array_items().len())
}

fn current(s: &mut PlayerState) -> RuleResult<(String, Value)> {
    let (id, data) = event::front(s, event::Kind::BattleShop)?;
    Ok((id, data["battleShop"].clone()))
}

fn save(s: &mut PlayerState, id: &str, shop: &Value) -> RuleResult {
    event::update(s, id, json!({"battleShop":shop}))
}

fn stock(s: &mut PlayerState, p: &Package, num: usize) -> RuleResult<Vec<Value>> {
    let theme = runtime::theme(s)?;
    let d = resource::detail(s, p)?;
    let gold = d
        .table("GameConst")
        .and_then(|r| r.nonempty_str("GoldItemId"))
        .or_internal("缺少商店货币")?;
    let owned = resource::held(s);
    let effects = effect::active(s, d);
    let scrap_shop = ext::ext_get_i64(s, &["rlv2", "run", "visit", "type"]) == Some(2097152);
    let mut slots = match theme.as_str() {
        "rogue_6" if scrap_shop => vec![48; num],
        "rogue_4" => vec![33, 7, 8, 13],
        "rogue_5" => vec![42, 7, 8, 13],
        "rogue_6" => vec![48, 7, 8],
        _ => vec![7, 9, 13],
    };
    slots.resize(num, 9);
    let mut pool: BTreeMap<i64, Vec<_>> = BTreeMap::new();
    for (id, item) in key_values(d.list("Items")) {
        let kind = item.i64_or_zero("Type");
        let rarity = item.i64_or_zero("Rarity");
        if !slots.contains(&kind) || owned.contains(id) {
            continue;
        }
        if kind == 9 && (!(2..=4).contains(&rarity) || item.i64_or_zero("SubType") != 0) {
            continue;
        }
        if !matches!(kind, 7 | 8) {
            pool.entry(kind).or_default().push((id, rarity));
        }
    }
    let mut goods = Vec::new();
    for (i, kind) in slots.into_iter().enumerate() {
        let (id, rarity, cost) = match kind {
            7 => (resource::draw(s, p, "recruit_ticket")?, 2, 4),
            8 => {
                let id = format!("{theme}_recruit_ticket_temp_6");
                d.dict_record("RecruitTickets", &id)
                    .or_internal("缺少临时招募券")?;
                (id, 2, 8)
            }
            _ => {
                let options = pool
                    .get_mut(&kind)
                    .filter(|v| !v.is_empty())
                    .or_internal("商店货池为空")?;
                let (id, rarity) =
                    options.remove(random::below(s, "shop", &i.to_string(), options.len())?);
                let price = match kind {
                    9 => rarity * 4,
                    13 => 8,
                    33 => 6,
                    42 => 4,
                    _ => rarity * 2,
                };
                (id.to_owned(), rarity, price)
            }
        };
        let rarity_name = match rarity {
            2 => "NORMAL",
            3 => "RARE",
            4 => "SUPER_RARE",
            _ => "NONE",
        };
        let item_type = resource::item_type(d, &id)?;
        let mut rate = 1.;
        let mut display = false;
        for e in &effects {
            if !e.accepts("id", gold)
                || !e.accepts("rarity", rarity_name)
                || !e.accepts("type", item_type)
            {
                continue;
            }
            match e.key {
                "shop_discount" | "shop_discount_rarity" => {
                    rate *= 1. + e.value("up").unwrap_or_default()
                }
                "shop_discount_item" => rate *= e.value("ratio").or_internal("缺少商品折扣")?,
                _ => continue,
            }
            display = true;
        }
        goods.push(json!({"index":i.to_string(),"itemId":id,"count":1,"priceId":gold,"priceCount":((cost as f64*rate).round() as i64).max(1),
            "origCost":cost,"displayPriceChg":display,"_retainDiscount":rate}));
    }
    Ok(goods)
}

fn recycle_goods(s: &mut PlayerState, theme: &str) -> Vec<Value> {
    let path: &[&str] = match theme {
        "rogue_4" => &["rlv2", "current", "module", "fragment", "fragments"],
        "rogue_6" => &["rlv2", "current", "module", "scrap", "inventory"],
        _ => return Vec::new(),
    };
    s.object_rows(path).into_iter().flatten().filter_map(|(key,row)|{
        if row.get_value("used")==Some(json!(true)){return None;}
        let item=row.get_str("id").or_else(||row.get_str("itemId"))?;
        let value=if theme=="rogue_6"{row.get_i64("value")?}else{1};
        Some(json!({"index":key.as_ref(),"itemId":item,"priceId":format!("{theme}_gold"),"priceCount":value,"origCost":value,"displayPriceChg":false,"count":1}))
    }).collect()
}

pub(super) fn open(s: &mut PlayerState, p: &Package, _now: i64) -> RuleResult {
    let theme = runtime::theme(s)?;
    let d = resource::detail(s, p)?;
    let (bank, extra, attack) = bank::open(s, d, &theme)?;
    let slots = match theme.as_str() {
        "rogue_1" | "rogue_2" => 5,
        "rogue_4" | "rogue_5" => 7,
        _ => 6,
    } + extra;
    let items = stock(s, p, slots)?;
    let zone = super::map::floor(s)?;
    let refresh = match theme.as_str() {
        "rogue_2" => 1,
        "rogue_4" => i64::from(sarkaz_level(s) >= 1),
        "rogue_5" => s.get_i64_or_zero(&[
            "rlv2",
            "outer",
            &theme,
            "buff",
            "unlocked",
            "rogue_5_outbuff_5",
        ]),
        "rogue_6" => {
            4 * s.get_i64_or_zero(&[
                "rlv2",
                "outer",
                &theme,
                "buff",
                "unlocked",
                "rogue_6_outbuff_10",
            ])
        }
        _ => 0,
    };
    let mut shop = json!({"id":if zone==1{"zone_1_shop"}else{"default_shop"},"bank":bank,"goods":items,
        "canBattle":attack,"hasBoss":theme!="rogue_1","refreshCnt":refresh,"showRefresh":refresh>0,
        "withdrawMethod":if theme=="rogue_2"{"exchange"}else{"fee_add"},"refreshMethod":if theme=="rogue_2"{"dice"}else{"direct"},"_done":false});
    if ext::ext_get_i64(s, &["rlv2", "run", "visit", "type"]) == Some(2097152) {
        shop["id"] = json!("scrap_shop");
        shop["bank"]["open"] = json!(false);
        shop["canBattle"] = json!(false);
        shop["hasBoss"] = json!(false);
    }
    if (theme == "rogue_4" && sarkaz_level(s) >= 2) || theme == "rogue_6" {
        shop["recycleGoods"] = json!(recycle_goods(s, &theme));
        shop["recycleCount"] = json!(5);
    }
    if d.table("GameConst")
        .and_then(|r| r.nonempty_str("ShopRefreshCostId"))
        .is_some()
    {
        shop["refreshCost"] = json!(if theme == "rogue_6" { 4 } else { 1 });
    }
    if shop["id"] != "scrap_shop"
        && ext::ext_get(s, &["rlv2", "run", "traderGone"]) == Some(json!(true))
    {
        shop["goods"] = json!([]);
        shop["canBattle"] = json!(false);
        shop["hasBoss"] = json!(false);
        shop["bank"]["open"] = json!(false);
        shop["refreshCnt"] = json!(0);
        shop["recycleCount"] = json!(0);
    }
    let id = event::insert(s, None, event::Kind::BattleShop, json!({"battleShop":shop}))?;
    ext::ext_set(
        s,
        &["rlv2", "run", "shop"],
        json!({"event":id,"round":0,"attacked":false}),
    )?;
    Ok(())
}

fn recycle(
    s: &mut PlayerState,
    p: &Context<'_>,
    index: &str,
    id: &str,
    now: i64,
    pushes: &mut Vec<Value>,
) -> RuleResult {
    let kind = resource::item_type(resource::detail(s, p)?, id)?;
    match kind {
        "FRAGMENT" => {
            let path = &["rlv2", "current", "module", "fragment", "fragments", index];
            let fragment = s.get(path).or_bad_request("构想不存在")?;
            RuleError::reject_if(fragment["used"] == true, "构想已消耗")?;
            let total = &["rlv2", "current", "module", "fragment", "totalWeight"];
            let remaining = s.get_i64_or_zero(total) - fragment["weight"].i64_or_zero();
            s.set_value(
                &[
                    "rlv2",
                    "current",
                    "module",
                    "fragment",
                    "fragments",
                    index,
                    "used",
                ],
                json!(true),
            )?;
            s.set_i64(total, remaining)?;
        }
        "SCRAP" => {
            pushes.extend(super::topic::scrap_discard(s, p, now, index)?);
        }
        _ => return Err(RuleError::internal(format!("未绑定回收物品 {id}"))),
    }
    resource::fact(s, "recycles", Some(kind), 1)
}

pub fn shop_action_with_pushes(
    s: &mut PlayerState,
    p: &Context<'_>,
    now: i64,
    buy: &[String],
    recycle_indices: &[String],
    leave: bool,
) -> RuleResult<(bool, Vec<Value>)> {
    let (id, mut shop) = current(s)?;
    let mut pushes = vec![];
    let mut costs = BTreeMap::<String, i64>::new();
    let mut rewards = Vec::new();
    let mut returns = Vec::new();
    for index in buy {
        let good = shop["goods"]
            .as_array_mut()
            .and_then(|v| {
                v.iter_mut()
                    .find(|g| g["index"] == index.as_str() && g["count"].i64_or_zero() > 0)
            })
            .or_bad_request("该商品已售罄")?;
        let currency = good
            .field_str("priceId")
            .or_internal("缺少价格货币")?
            .to_owned();
        *costs.entry(currency).or_default() +=
            good.field_i64("priceCount").or_internal("缺少报价")?;
        rewards.push(good.field_str("itemId").or_internal("缺少商品")?.to_owned());
        good["count"] = json!(good["count"].i64_or_zero() - 1);
    }
    if !recycle_indices.is_empty() {
        let available = shop["recycleCount"].i64_or_zero();
        RuleError::reject_if(available < recycle_indices.len() as i64, "回收额度不足")?;
        shop["recycleCount"] = json!(available - recycle_indices.len() as i64);
        let mut seen = BTreeSet::new();
        for index in recycle_indices {
            let good = shop["recycleGoods"]
                .array_items()
                .find(|v| v["index"] == index.as_str() && seen.insert(index))
                .or_bad_request("未发布的回收请求")?;
            returns.push(good.clone());
        }
    }
    for (currency, amount) in costs {
        resource::pay(s, p, &currency, amount)?;
    }
    for good in returns {
        recycle(
            s,
            p,
            good["index"].str_or_empty(),
            good["itemId"].str_or_empty(),
            now,
            &mut pushes,
        )?;
        resource::grant(
            s,
            p,
            now,
            good["priceId"].str_or_empty(),
            good["priceCount"].i64_or_zero(),
            "recycle",
            &mut pushes,
        )?;
    }
    for item in &rewards {
        resource::grant(s, p, now, item, 1, "shop", &mut pushes)?;
        runtime::count(s, "cntShopBuy", 1)?;
    }
    if shop.get("recycleGoods").is_some() {
        let theme = runtime::theme(s)?;
        shop["recycleGoods"] = json!(recycle_goods(s, &theme));
    }
    if leave && event::first_kind(s) == Some(event::Kind::Recruit) {
        save(s, &id, &shop)?;
        ext::ext_set_i64(s, &["rlv2", "run", "shop", "leaveAt"], now)?;
    } else if leave {
        event::consume(s, &id)?;
        ext::ext_remove(s, &["rlv2", "run", "shop"])?;
        pushes.extend(lifecycle::finish_visit(s, p, now)?);
    } else {
        save(s, &id, &shop)?;
    }
    Ok((
        leave || !buy.is_empty() || !recycle_indices.is_empty(),
        pushes,
    ))
}

pub(super) fn resume_leave(s: &mut PlayerState, p: &Package) -> RuleResult {
    let Some(now) = ext::ext_get_i64(s, &["rlv2", "run", "shop", "leaveAt"]) else {
        return Ok(());
    };
    let event_id =
        ext::ext_get_str(s, &["rlv2", "run", "shop", "event"]).or_internal("缺少待离开商店事件")?;
    if event::first_id(s).as_deref() == Some(event_id.as_str()) {
        event::consume(s, &event_id)?;
        ext::ext_remove(s, &["rlv2", "run", "shop"])?;
        lifecycle::finish_visit(s, p, now)?;
    }
    Ok(())
}

fn reroll(s: &mut PlayerState, p: &Package, shop: &mut Value, limit: usize) -> RuleResult {
    let goods = shop["goods"].as_array_mut().or_internal("商店缺少货架")?;
    let fresh = stock(s, p, goods.len())?;
    let mut slots: Vec<_> = (0..goods.len()).collect();
    for _ in 0..limit.min(slots.len()) {
        let i = slots.remove(random::below(s, "shop", "reroll", slots.len())?);
        goods[i] = fresh[i].clone();
    }
    let path = &["rlv2", "run", "shop", "round"];
    let n = ext::ext_get_i64(s, path).unwrap_or_default();
    ext::ext_set_i64(s, path, n + 1)?;
    Ok(())
}

pub fn refresh_shop(s: &mut PlayerState, p: &Package, now: i64) -> RuleResult<bool> {
    let (id, mut shop) = current(s)?;
    let count = shop["refreshCnt"].i64_or_zero();
    RuleError::reject_if(count <= 0, "商店刷新次数不足")?;
    shop["refreshCnt"] = json!(count - 1);
    if shop["refreshMethod"] == "dice" {
        let dice = s
            .get_str(&["rlv2", "current", "module", "dice", "id"])
            .or_internal("骰子缺失")?;
        let d = p
            .record(RLV2_TABLE, "Modules", "rogue_2")
            .and_then(|m| m.table("Dice"))
            .or_internal("骰子规则缺失")?;
        let faces = d
            .dict_record("Dice", &dice)
            .and_then(|v| v.i64("DiceFaceCount"))
            .or_internal("缺少骰子面数")?;
        let good = d
            .dict_record("DiceRuleGroups", "rogue_2_dicegroup_5")
            .and_then(|v| v.i64("MinGoodNum"))
            .or_internal("商店检定规则缺失")?;
        resource::pay(s, p, "rogue_2_dice", 1)?;
        let roll = random::below(s, "dice", "shop", faces as usize)? as i64 + 1;
        event::insert(
            s,
            Some(&id),
            event::Kind::Dice,
            json!({"dice":{"result":{"diceRoll":roll,"diceEventId":if roll>=good{"rogue_2_diceEve_10"}else{"rogue_2_diceEve_11"},"diceRuleGroupId":"rogue_2_dicegroup_5"},"rerollCount":0,"_isSancheck":false,"_done":false,"_history":[]}}),
        )?;
        effect::on_dice(s, p, now, &mut vec![])?;
    } else {
        if let Some(currency) = resource::detail(s, p)?
            .table("GameConst")
            .and_then(|g| g.nonempty_str("ShopRefreshCostId"))
        {
            resource::pay(s, p, currency, shop["refreshCost"].i64_or_zero())?;
        }
        if runtime::theme(s)? == "rogue_6" {
            shop["refreshCost"] = json!(shop["refreshCost"].i64_or_zero() + 4);
        }
        reroll(s, p, &mut shop, usize::MAX)?;
    }
    save(s, &id, &shop)?;
    Ok(true)
}

pub(super) fn finish_dice_refresh(s: &mut PlayerState, p: &Package, roll: i64) -> RuleResult {
    let (id, mut shop) = current(s)?;
    reroll(s, p, &mut shop, if roll >= 5 { usize::MAX } else { 2 })?;
    save(s, &id, &shop)
}

pub fn confirm_trader_return(s: &mut PlayerState) -> RuleResult<bool> {
    let path = &["rlv2", "current", "player", "status", "traderReturn"];
    if s.get(path).is_none_or(|v| v.is_null()) {
        return Ok(false);
    }
    Ok(s.set_value(path, Value::Null)?)
}

pub fn shop_battle_start(s: &mut PlayerState, p: &Package, _now: i64) -> RuleResult<bool> {
    let (id, mut shop) = current(s)?;
    RuleError::reject_if(shop["canBattle"] != true, "当前不可攻击商店")?;
    let stage = match (runtime::theme(s)?.as_str(), super::map::floor(s)? >= 4) {
        ("rogue_2", true) => "ro2_ev_5",
        ("rogue_2", false) => "ro2_ev_4",
        ("rogue_3", true) => "ro3_ev_7",
        ("rogue_3", false) => "ro3_ev_6",
        ("rogue_4", true) => "ro4_ev_2",
        ("rogue_4", false) => "ro4_ev_1",
        ("rogue_5", true) => "ro5_e_t_6",
        ("rogue_5", false) => "ro5_t_6",
        ("rogue_6", true) => "ro6_t_7",
        ("rogue_6", false) => "ro6_t_6",
        _ => return Err(RuleError::bad_request("本主题没有商店作战")),
    };
    resource::detail(s, p)?
        .dict_record("Stages", stage)
        .or_internal("缺少商店关卡定义")?;
    shop["canBattle"] = json!(false);
    shop["bank"]["open"] = json!(false);
    shop["refreshCnt"] = json!(0);
    save(s, &id, &shop)?;
    ext::ext_set(s, &["rlv2", "run", "shop", "attacked"], json!(true))?;
    battle::queue(s, stage, "shop")?;
    let (battle_id, mut content) = event::front(s, event::Kind::Battle)?;
    let exclude: Vec<_> = shop["goods"]
        .array_items()
        .filter_map(|v| v.field_str("itemId"))
        .collect();
    content["battle"]["addExcludeList"] = json!(exclude);
    event::update(s, &battle_id, content)?;
    Ok(true)
}

pub(super) fn battle_result(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    success: bool,
) -> RuleResult<Vec<Value>> {
    let (id, mut shop) = current(s)?;
    if !success {
        event::consume(s, &id)?;
        return lifecycle::finish_visit(s, p, now);
    }
    ext::ext_set(s, &["rlv2", "run", "traderGone"], json!(true))?;
    if runtime::theme(s)? == "rogue_6" {
        event::consume(s, &id)?;
        return lifecycle::finish_visit(s, p, now);
    }
    for good in shop["goods"].as_array_mut().or_internal("缺少商店商品")? {
        good["priceCount"] = json!(0);
        good["_retainDiscount"] = json!(0);
        good["displayPriceChg"] = json!(false);
    }
    shop["hasBoss"] = json!(false);
    save(s, &id, &shop)?;
    Ok(vec![])
}
