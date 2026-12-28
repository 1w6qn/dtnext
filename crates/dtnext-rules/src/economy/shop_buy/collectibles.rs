//! Native furnishing, skin and potential-item transactions.

use super::*;

fn furniture_price(good: &Value, cost_type: Option<&str>) -> RuleResult<(Currency, i64)> {
    let (currency, key) = match cost_type {
        Some("COIN_FURN") => (Currency::item(FURNI_COIN, Some("MATERIAL")), "priceCoin"),
        Some("DIAMOND") => (Currency::item(DIAMOND, Some("DIAMOND")), "priceDia"),
        _ => {
            return Err(RuleError::bad_request(
                "家具支付方式必须为 COIN_FURN 或 DIAMOND",
            ))
        }
    };
    let price = good.field_i64(key)
        .filter(|price| *price > 0)
        .or_bad_request("商品不支持该支付方式")?;
    Ok((currency, price))
}

pub(super) fn buy_furni_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
    buy_count: i64,
    cost_type: Option<&str>,
) -> RuleResult<BuyOutcome> {
    let buy_count = positive_count(buy_count)?;
    let Some(good) = open_good(tables.table(ShopListKind::Furni), "goods", good_id, now) else {
        return Ok(BuyOutcome::rejected());
    };
    let id = good
        .field_str("furniId")
        .filter(|id| !id.is_empty())
        .or_internal("家具商品缺少家具定义")?;
    let (currency, price) = furniture_price(good, cost_type)?;
    StoreOrder {
        store: Store::Standard(ShopListKind::Furni),
        good_id,
        count: buy_count,
        price,
        currency,
        avail: good.field_i64("count").or_internal("家具商品缺少限购数量")?,
        delivery: Delivery {
            id,
            ty: "FURN",
            quantity: 1,
            voucher: None,
        },
    }
    .settle(state, package, now)
}

pub(super) fn buy_furni_group(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    group_id: Option<&str>,
    goods: &Value,
    cost_type: Option<&str>,
) -> RuleResult<BuyOutcome> {
    let goods = some_or!(
        goods.as_array().filter(|goods| !goods.is_empty()),
        return Ok(BuyOutcome::rejected())
    );
    let table = tables.table(ShopListKind::Furni);
    let group_id = group_id.filter(|id| !id.is_empty());
    let group = table["groups"]
        .array_items()
        .find(|group| group.field_str("packageId") == group_id && good_window_open(group, now));
    let members = some_or!(
        group.and_then(|group| group.field_array("goodList")),
        return Ok(BuyOutcome::rejected())
    );
    let mut counts = std::collections::BTreeMap::new();
    for entry in goods {
        let id = entry
            .field_str("id")
            .filter(|id| !id.is_empty())
            .or_bad_request("家具商品编号无效")?;
        if !members
            .iter()
            .any(|member| member.field_str("goodId") == Some(id))
        {
            return Ok(BuyOutcome::rejected());
        }
        let count = positive_count(entry.field_i64("count").or_bad_request("家具数量无效")?)?;
        let total = counts.entry(id).or_insert(0i64);
        *total = positive_count(total.checked_add(count).or_bad_request("家具数量溢出")?)?;
    }
    let mut history = PurchaseHistory::load(state, "FURNI");
    let mut rewards = Vec::with_capacity(counts.len());
    let mut total = 0i64;
    let mut currency = None;
    for (&id, &count) in &counts {
        let good = some_or!(
            open_good(table, "goods", id, now),
            return Ok(BuyOutcome::rejected())
        );
        let cap = good.field_i64("count").or_internal("家具商品缺少限购数量")?;
        if history.exceeds(id, count, cap) {
            return Ok(BuyOutcome::rejected());
        }
        let furni = good
            .field_str("furniId")
            .filter(|id| !id.is_empty())
            .or_internal("家具商品缺少家具定义")?;
        let (pay, price) = furniture_price(good, cost_type)?;
        currency = Some(pay);
        total = total
            .checked_add(checked_product(price, count)?)
            .or_bad_request("家具购买总额溢出")?;
        rewards.push(RewardBundle::new(furni, count, "FURN"));
    }
    if !charge(
        state,
        package,
        now,
        &currency.expect("nonempty goods"),
        total,
    )? {
        return Ok(BuyOutcome::rejected());
    }
    for (id, count) in counts {
        history.add(id, count)?;
    }
    history.save(state, "FURNI")?;
    let mut items = Vec::new();
    for reward in rewards {
        for item in grant_rewards(state, package, now, &[reward])? {
            merge_item(&mut items, item);
        }
    }
    Ok(BuyOutcome::accepted(items))
}

fn acquire_shop_skin(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    good_id: &str,
    skin_id: &str,
    pay: impl FnOnce(&mut PlayerState) -> RuleResult<bool>,
) -> RuleResult<BuyOutcome> {
    if !skin_exists(package, skin_id) || state.owns_skin(skin_id) || !pay(state)? {
        return Ok(BuyOutcome::rejected());
    }
    let mut history = PurchaseHistory::load(state, "SKIN");
    history.add(good_id, 1)?;
    history.save(state, "SKIN")?;
    let reward = RewardBundle::new(skin_id, 1, "CHAR_SKIN");
    Ok(BuyOutcome::accepted(grant_rewards(
        state,
        package,
        now,
        &[reward],
    )?))
}

pub(super) fn buy_skin_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
) -> RuleResult<BuyOutcome> {
    let table = tables.table(ShopListKind::Skin);
    let good = some_or!(
        open_good(table, "goodList", good_id, now),
        return Ok(BuyOutcome::rejected())
    );
    if good.field_str("currencyUnit") != Some("DIAMOND") {
        return Ok(BuyOutcome::rejected());
    }
    let skin_id = some_or!(good.field_str("skinId"), return Ok(BuyOutcome::rejected()));
    let price = good.field_i64("price").or_internal("皮肤商品缺少价格")?;
    RuleError::internal_if(price < 0, "皮肤商品价格无效")?;
    if !dtnext_rules_core::activity::stage_cleared(state, "main_00-11") {
        return Ok(BuyOutcome::rejected());
    }
    let currency = Currency::item(DIAMOND, Some("DIAMOND"));
    atomic_purchase(state, |candidate| {
        let out = acquire_shop_skin(candidate, package, now, good_id, skin_id, |p| {
            charge(p, package, now, &currency, price)
        })?;
        if out.accepted {
            if let Some(avatar) = good.field_str("firstSaleAvatar") {
                dtnext_rules_core::item::grant(
                    candidate,
                    package,
                    now,
                    avatar,
                    "PLAYER_AVATAR",
                    1,
                )?;
            }
        }
        Ok(out)
    })
}

pub const REVIEW_SKIN_VOUCHER: &str = "voucher_skin_2";

pub fn review_skin_voucher_detail(
    package: Option<&Package>,
    tables: &ShopTables,
    now: i64,
) -> Option<Value> {
    review_skin_voucher(package, tables, now).as_ref().map(crate::depot::detail_json)
}

/// 最新已生效的罗德岛风尚回顾，不使用普通商店的 isRedeem 白名单。
fn review_skin_voucher(
    package: Option<&Package>,
    tables: &ShopTables,
    now: i64,
) -> Option<crate::depot::VoucherInfo> {
    let skin = tables.table(ShopListKind::Skin);
    let package = package?;
    if item_type_of(Some(package), REVIEW_SKIN_VOUCHER).as_deref() != Some("VOUCHER_SKIN_V2") {
        return None;
    }
    let periods = skin.field_array("reviewVoucherPeriods");
    let (start, end, description, items) = if let Some(rows) = periods {
        let row = rows
            .iter()
            .filter(|row| row["startTs"].as_i64().is_some_and(|ts| ts > 0 && ts <= now))
            .max_by_key(|row| row["startTs"].as_i64())?;
        let (start, end) = crate::depot::explicit_window(&row["validTimeInfo"])?;
        let items = row["skinIds"]
            .as_array()?
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<_>>>()?;
        (start, end, row["description"].as_str().unwrap_or_default(), items)
    } else {
        // 回顾入场券在商店下架后仍有效，成员按首次加入的期序累积。
        let recall = &skin["recall"];
        let period = recall["periods"]
            .as_array()?
            .iter()
            .rposition(|row| row[0].as_i64().is_some_and(|ts| ts > 0 && ts <= now))? + 1;
        let items = recall["members"]
            .object_entries()
            .filter(|(_, row)| row[0].as_u64().is_some_and(|n| n > 0 && n <= period as u64))
            .map(|(id, _)| id.as_str())
            .collect();
        (-1, -1, "", items)
    };
    if !crate::depot::in_time(start, end, now) {
        return None;
    }
    let mut unique = std::collections::BTreeSet::new();
    if items.is_empty() || items.len() > 512 {
        return None;
    }
    let mut grants = Vec::with_capacity(items.len());
    for id in items {
        if id.is_empty() || !skin_exists(Some(package), id) || !unique.insert(id) {
            return None;
        }
        grants.push(RewardBundle::new(id, 1, "CHAR_SKIN"));
    }
    Some(crate::depot::VoucherInfo {
        voucher_type: "SKIN_VOUCHER".into(),
        pick_num: 1,
        bg_desc: Some(String::new()),
        description: description.to_owned(),
        extra: json!({}),
        items: grants,
        valid_time: Some((start, end)),
    })
}

pub fn redeem_review_skin(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &ShopTables,
    now: i64,
    skin_id: &str,
    inst_id: Option<i64>,
) -> RuleResult<BuyOutcome> {
    atomic_purchase(state, |state| {
        let Some(reward) = review_skin_voucher(package, tables, now)
            .and_then(|info| info.items.into_iter().find(|item| item.id == skin_id))
        else {
            return Ok(BuyOutcome::rejected());
        };
        if inst_id.is_none() || state.owns_skin(skin_id) {
            return Ok(BuyOutcome::rejected());
        }
        if !charge_consumable(state, now, REVIEW_SKIN_VOUCHER, inst_id, 1)? {
            return Ok(BuyOutcome::rejected());
        }
        let items = grant_rewards(state, package, now, &[reward])?;
        if items.is_empty() {
            return Ok(BuyOutcome::rejected());
        }
        Ok(BuyOutcome::accepted(items))
    })
}

struct Blindbox<'a> {
    options: Vec<(&'a str, u64)>,
    price: i64,
    cap: i64,
}

fn blindbox_options<'a>(
    package: &Package,
    row: &'a Value,
    now: i64,
) -> Option<Blindbox<'a>> {
    let price = row.field_i64("price")?;
    let cap = row.field_i64("count")?;
    let start = row["startDateTime"].as_i64()?;
    let end = row["endDateTime"].as_i64()?;
    if start <= 0
        || start >= end
        || now < start
        || now > end
        || row["goodId"].str_or_empty().is_empty()
        || row["currencyUnit"] != "DIAMOND_SHD"
        || !(1..=i64::from(i32::MAX)).contains(&price)
        || !(1..=100).contains(&cap)
        || row["gachaItemInfo"]["chooseSkinVoucherId"] != REVIEW_SKIN_VOUCHER
    {
        return None;
    }
    let skins = row.pointer("/gachaItemInfo/skins")?.as_array()?;
    let weights = row["weights"].as_object()?;
    let size = skins.len();
    if skins.is_empty() || size > 512 || size != weights.len() {
        return None;
    }
    let mut ids = std::collections::BTreeSet::new();
    let mut options = Vec::with_capacity(size);
    for skin in skins {
        let id = skin["skinId"].as_str().filter(|id| !id.is_empty())?;
        if !ids.insert(id) || !skin_exists(Some(package), id) {
            return None;
        }
        let weight = weights
            .get(id)?
            .as_u64()
            .filter(|n| (1..=1_000_000_000).contains(n))?;
        options.push((id, weight));
    }
    Some(Blindbox { options, price, cap })
}

pub(crate) fn blindbox_open(package: Option<&Package>, row: &Value, now: i64) -> bool {
    package.is_some_and(|pkg| blindbox_options(pkg, row, now).is_some())
}

pub(super) fn buy_gacha_skin_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &ShopTables,
    now: i64,
    good_id: &str,
    seed: u64,
) -> RuleResult<BuyOutcome> {
    let Some(package) = package else {
        return Ok(BuyOutcome::rejected());
    };
    let mut rows = tables
        .table(ShopListKind::Skin)
        .field_array("gachaGoodList")
        .into_iter()
        .flatten()
        .filter(|row| row["goodId"].as_str() == Some(good_id));
    let row = some_or!(
        rows.next().filter(|_| rows.next().is_none()),
        return Ok(BuyOutcome::rejected())
    );
    let Blindbox { options, price, cap } = some_or!(
        blindbox_options(package, row, now),
        return Ok(BuyOutcome::rejected())
    );
    let mut history = PurchaseHistory::load(state, "SKIN");
    if history.exceeds(good_id, 1, cap)
        || review_skin_voucher(Some(package), tables, now).is_none()
    {
        return Ok(BuyOutcome::rejected());
    }
    let eligible: Vec<_> = options
        .into_iter()
        .filter(|(id, _)| !state.owns_skin(id))
        .collect();
    let (skin_id, reward) = if eligible.is_empty() {
        (
            None,
            RewardBundle::new(REVIEW_SKIN_VOUCHER, 1, "VOUCHER_SKIN_V2"),
        )
    } else {
        let total: u64 = eligible.iter().map(|item| item.1).sum();
        let mut draw = crate::random::splitmix64(seed) % total;
        let id = eligible
            .into_iter()
            .find_map(|(id, weight)| {
                if draw < weight {
                    Some(id)
                } else {
                    draw -= weight;
                    None
                }
            })
            .expect("positive blindbox weights");
        (Some(id.to_owned()), RewardBundle::new(id, 1, "CHAR_SKIN"))
    };
    if !charge(
        state,
        Some(package),
        now,
        &Currency::item("4003", Some("DIAMOND_SHD")),
        price,
    )? {
        return Ok(BuyOutcome::rejected());
    }
    let items = grant_rewards(state, Some(package), now, &[reward])?;
    if items.is_empty() {
        return Ok(BuyOutcome::rejected());
    }
    history.add(good_id, 1)?;
    history.save(state, "SKIN")?;
    Ok(BuyOutcome {
        accepted: true,
        items,
        reward_items: Vec::new(),
        selected_char: None,
        skin_id,
    })
}

pub fn decompose_potential_item(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    classic: bool,
    char_inst_ids: &[String],
) -> RuleResult<BuyOutcome> {
    atomic_purchase(state, |state| {
        let converters = some_or!(
            potential_converters(package, classic),
            return Ok(BuyOutcome::rejected())
        );
        RuleError::reject_if(char_inst_ids.is_empty(), "未指定要分解的干员信物")?;
        let mut seen: Vec<String> = Vec::new();
        let mut costs: Vec<(String, i64)> = Vec::new();
        let mut rewards: Vec<RewardBundle> = Vec::new();
        for inst_id in char_inst_ids {
            let char_id = state
                .get_str(&["troop", "chars", inst_id.as_str(), "charId"])
                .or_bad_request("干员实例不存在")?;
            let char = some_or!(
                package.record(CHAR_TABLE, CHAR_CONTAINER, &char_id),
                continue
            );
            let max_potential = char
                .i64("MaxPotentialLevel")
                .filter(|maximum| *maximum > 0)
                .or_internal("干员潜能配置缺失")?;
            if state.get_i64_or_zero(&["troop", "chars", inst_id.as_str(), "potentialRank"])
                < max_potential
            {
                return Err(RuleError::bad_request("只能兑换满潜能干员多余的信物"));
            }
            let rarity = dtnext_rules_core::character::character_rarity(&char)
                .or_internal("干员稀有度配置缺失")?;
            let field = if classic {
                "ClassicPotentialItemId"
            } else {
                "PotentialItemId"
            };
            let potential_item_id = some_or!(char.str(field), continue);
            if potential_item_id.is_empty() || seen.iter().any(|known| known == potential_item_id) {
                continue;
            }
            seen.push(potential_item_id.to_string());
            let count = state.inventory_count(potential_item_id);
            if count <= 0 || count > i64::from(i32::MAX) {
                continue;
            }
            let conversion = some_or!(converters.get(&rarity), continue);
            costs.push((potential_item_id.to_string(), count));
            rewards.push(RewardBundle::new(
                &conversion.id,
                checked_product(conversion.count, count)?,
                &conversion.item_type,
            ));
        }
        if costs.is_empty() {
            return Ok(BuyOutcome::accepted(Vec::new()));
        }
        for (item_id, count) in &costs {
            Resource::Inventory(item_id).debit(state, Some((package, now)), item_id, *count)?;
        }
        let items = grant_rewards(state, Some(package), now, &rewards)?;
        Ok(BuyOutcome::accepted(items))
    })
}

fn potential_converters(
    package: &Package,
    classic: bool,
) -> Option<std::collections::BTreeMap<i64, RewardBundle>> {
    let root = package.root(GACHA_TABLE)?;
    let field = if classic {
        "ClassicPotentialMaterialConverter"
    } else {
        "PotentialMaterialConverter"
    };
    let list = root.table(field)?.list("Items")?;
    let mut out = std::collections::BTreeMap::new();
    for index in 0..list.len() {
        let entry = list.table(index)?;
        let rarity = entry.i64("Key")?;
        let reward = RewardBundle::try_from_record(package, entry.table("Value")?, |id| !id.is_empty()).ok()?;
        if out.insert(rarity, reward).is_some() {
            return None;
        }
    }
    Some(out)
}

pub fn use_voucher_skin(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
    skin_id_hint: Option<&str>,
    item_id_hint: Option<&str>,
    inst_id: Option<i64>,
) -> RuleResult<BuyOutcome> {
    if item_id_hint == Some(REVIEW_SKIN_VOUCHER) {
        return match skin_id_hint {
            Some(id) if good_id == id || good_id.strip_prefix("SS_") == Some(id) => {
                redeem_review_skin(state, package, tables, now, id, inst_id)
            }
            _ => Ok(BuyOutcome::rejected()),
        };
    }
    atomic_purchase(state, |state| {
        let (Some(inst), Some(skin), Some(item)) = (
            inst_id,
            skin_id_hint.filter(|id| !id.is_empty()),
            item_id_hint.filter(|id| !id.is_empty()),
        ) else {
            return Err(RuleError::bad_request(
                "皮肤兑换必须指定物品、皮肤与有效实例编号",
            ));
        };
        let table = tables.table(ShopListKind::Skin);
        let good = some_or!(
            open_good(table, "goodList", good_id, now),
            return Ok(BuyOutcome::rejected())
        );
        // currencyUnit 是客户端 ShopCurrencyUnit 枚举，TICKET 不是物品 ID。
        if good.field_bool("isRedeem") != Some(true)
            || !matches!(
                good.field_str("currencyUnit"),
                Some("CASH" | "DIAMOND" | "TICKET" | "DIAMOND_SHD")
            )
            || item != "voucher_skin"
            || item_type_of(package, item).as_deref() != Some("VOUCHER_SKIN")
            || good.field_str("skinId").is_some_and(|id| id != skin)
        {
            return Ok(BuyOutcome::rejected());
        }
        use dtnext_rules_core::character::GAME_DATA_TABLE;
        let vouchers = package
            .and_then(|package| package.root(GAME_DATA_TABLE))
            .and_then(|root| root.i64("VoucherSkinRedeem"))
            .filter(|&count| (1..=i64::from(i32::MAX)).contains(&count))
            .or_bad_request("当前原包缺少普通时装自选凭证用量")?;
        acquire_shop_skin(state, package, now, good_id, skin, |state| {
            charge_consumable(state, now, item, Some(inst), vouchers)
        })
    })
}
