use super::encounter::{self, Effect};
use super::*;
use dtnext_rules_core::reset::{game_day_key, game_day_start_from_key};

pub(super) fn shop_info(dex: &Dex, content: &Content<'_>, now: i64) -> RuleResult<Value> {
    let stock = shelf(content, now)?;
    Ok(json!({"code": OK, "shopId": "ARKDUEL", "shopInfo": {
        "nextRefreshTs": millis(game_day_start_from_key(game_day_key(now) + 1)),
        "items": stock.iter().enumerate().map(|(index, item)| json!({
            "index": index + 1, "itemId": item.id, "price": item.price,
            "count": item.stock.saturating_sub(sold(dex, now, item.id)),
        })).collect::<Vec<_>>()
    }}))
}

struct Product {
    id: i64,
    price: i64,
    stock: i64,
}

fn shelf(content: &Content<'_>, now: i64) -> RuleResult<Vec<Product>> {
    let mut rng = SeededRng::new(game_day_key(now) as u64);
    let mut ids = vec![5004, 5005, 5006];
    let last_lure = if now >= PHASE_TWO { 5012 } else { 5011 };
    for mut pool in [
        (5007..=last_lure).collect::<Vec<_>>(),
        (5014..=5021).collect(),
    ] {
        for _ in 0..2 {
            let index = random_index(&mut rng, pool.len());
            ids.push(pool.remove(index));
        }
    }
    ids.into_iter()
        .map(|id| {
            RuleError::internal_if(content.item(id).is_none(), "奇象商店商品缺少内容包记录")?;
            // 国服 2026 夏日嘉年华，PRTS 奇象记录。价格和库存由货架下发。
            let (price, stock) = match id {
                5004 => (40, 99),
                5005 => (60, 99),
                5006 | 5016 => (250, 2),
                5012 => (250, 1),
                5014 => (40, 5),
                _ => (60, 5),
            };
            Ok(Product { id, price, stock })
        })
        .collect()
}

fn sold(dex: &Dex, now: i64, id: i64) -> i64 {
    if dex.sold_day == Some(game_day_key(now)) {
        dex.sold.get(&id).copied().unwrap_or(0)
    } else {
        0
    }
}

pub(super) fn buy_item(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
) -> RuleResult<Value> {
    let index = integer(args, "index")?;
    let count = count(args)?;
    let stock = shelf(content, now)?;
    let Some(item) = index
        .checked_sub(1)
        .and_then(|n| usize::try_from(n).ok())
        .and_then(|index| stock.get(index))
    else {
        return Ok(json!({"code": 602}));
    };
    let sold = sold(dex, now, item.id);
    if count > item.stock - sold {
        return Ok(json!({"code": 604}));
    }
    let price = item.price * count;
    if dex.coin < price {
        return Ok(json!({"code": 603}));
    }
    let owned = dex.items.get(&item.id).copied().unwrap_or(0);
    let limit = content
        .item(item.id)
        .and_then(|item| item.i64("StackLimit"))
        .filter(|limit| *limit > 0)
        .unwrap_or(i64::MAX);
    let Some(new) = owned.checked_add(count).filter(|new| *new <= limit) else {
        return Ok(json!({"code": 605}));
    };
    if dex.sold_day != Some(game_day_key(now)) {
        dex.sold_day = Some(game_day_key(now));
        dex.sold.clear();
    }
    dex.sold.insert(item.id, sold + count);
    dex.coin -= price;
    dex.items.insert(item.id, new);
    Ok(
        json!({"code": OK, "index": index, "itemId": item.id, "count": count, "price": price, "currentCoin": dex.coin, "itemCount": new}),
    )
}

impl ActiveLure {
    fn extend(
        dex: &Dex,
        content: &Content<'_>,
        id: i64,
        count: i64,
        effect: Effect,
    ) -> RuleResult<Option<Self>> {
        if dex
            .encounter
            .as_ref()
            .is_some_and(|encounter| encounter.battle_id.is_some())
        {
            return Ok(None);
        }
        let prior = dex
            .active_lure
            .as_ref()
            .filter(|lure| lure.item_id == id)
            .map_or(0, |lure| lure.uses);
        let uses = effect
            .uses
            .checked_mul(count)
            .and_then(|uses| uses.checked_add(prior))
            .or_bad_request("诱引剂次数超出上限")?;
        let limit = content
            .item(id)
            .and_then(|item| item.i64("MaxEffectCount"))
            .filter(|limit| *limit > 0)
            .unwrap_or(i64::MAX);
        Ok((uses <= limit).then_some(Self { item_id: id, uses }))
    }
}

pub(super) fn use_item(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
    uid: &str,
) -> RuleResult<Value> {
    let id = integer(args, "itemId")?;
    let count = count(args)?;
    let owned = dex.items.get(&id).copied().unwrap_or(0);
    if owned < count {
        return Ok(json!({"code": 606}));
    }
    let Some(effect) = encounter::item_effect(content, id)? else {
        return Ok(json!({"code": 606}));
    };
    let mut removed_lure = None;
    let pheromone = if effect.summon {
        if count != 1 {
            return Ok(json!({"code": 606}));
        }
        let map_id = integer(args, "mapId")?;
        if encounter::capture_map(map_id).is_err() {
            return Ok(json!({"code": 609}));
        }
        let spawn_id = super::id(&args["spawnId"])?;
        let expires_at = integer(args, "expiresAt")?;
        RuleError::internal_if(
            spawn_id == 0 || spawn_id > MAX_JSON_ID || expires_at <= now,
            "信息素生成编号或有效期无效",
        )?;
        let encounter = encounter::create(dex, content, args, now, uid, Some(effect))?;
        let Some(encounter) = encounter else {
            return Ok(json!({"code": 608}));
        };
        let creature = &encounter.creatures[0];
        Some(Pheromone {
            id: spawn_id,
            map_id,
            expires_at,
            template_id: creature.template_id,
            persona: creature.persona,
        })
    } else {
        let Some(lure) = ActiveLure::extend(dex, content, id, count, effect)? else {
            return Ok(json!({"code": 606}));
        };
        removed_lure = dex
            .active_lure
            .as_ref()
            .map(|lure| lure.item_id)
            .filter(|old| *old != id);
        dex.active_lure = Some(lure);
        if dex
            .encounter
            .as_ref()
            .is_some_and(|encounter| !encounter.guide)
        {
            dex.encounter = None;
        }
        None
    };
    dex.items.insert(id, owned - count);
    Ok(
        json!({"code": OK, "itemId": id, "itemCount": owned - count, "coin": dex.coin, "pheromone": pheromone,
            "activeLure": dex.active_lure, "removedLureId": removed_lure}),
    )
}
