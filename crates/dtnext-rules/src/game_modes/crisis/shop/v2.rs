use super::*;
use crate::char_ops::char_object;
use crate::ext::{ext_get, ext_set};
use crate::grant::grant_rewards_with_chars;

const CATALOG: &str = include_str!("../../../../../../data/crisis-shop/prts-v2-permanent.json");
const LAST_ORDER: i64 = 6;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PermanentCatalog {
    sources: Vec<String>,
    available_from: i64,
    coin_transfer_ts: i64,
    permanent: Vec<Good>,
    progress: Vec<Progress>,
    shop_keys: BTreeMap<String, ShopKey>,
    classic_keys: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ShopKey {
    official_id: String,
    #[serde(default)]
    supply_time: i64,
    rarity: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Progress {
    good_id: String,
    progress_id: String,
    certificate_id: String,
    activity_shop_id: String,
    slot_id: i64,
    tiers: Vec<Tier>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Tier {
    display_name: String,
    item: Item,
    price: i64,
}

impl PermanentCatalog {
    pub(super) fn load(document: &Document) -> Result<Self, RuleError> {
        let catalog: Self = serde_json::from_str(CATALOG).map_err(|_| invalid_catalog())?;
        if catalog.sources.is_empty()
            || !catalog.sources.iter().all(|source| valid_text(source))
            || catalog.available_from <= 0
            || catalog.coin_transfer_ts <= catalog.available_from
        {
            return Err(invalid_catalog());
        }
        let mut ids = BTreeSet::new();
        for good in &catalog.permanent {
            good.validate(true, true)?;
            if !ids.insert(good.good_id.as_str()) {
                return Err(invalid_catalog());
            }
        }
        let base_ids: BTreeSet<_> = document
            .v2
            .values()
            .flat_map(|season| {
                season
                    .permanent
                    .iter()
                    .chain(&season.season)
                    .map(|good| good.good_id.as_str())
            })
            .collect();
        if !ids.is_disjoint(&base_ids) {
            return Err(invalid_catalog());
        }
        let extra_ids = ids.clone();
        ids.extend(base_ids);
        let mut aliases = BTreeSet::new();
        for (local, key) in &catalog.shop_keys {
            if !ids.contains(local.as_str())
                || ids.contains(key.official_id.as_str())
                || !valid_text(&key.official_id)
                || !aliases.insert(key.official_id.as_str())
                || key.supply_time < -1
                || key
                    .rarity
                    .as_deref()
                    .is_some_and(|r| !matches!(r, "common" | "rare" | "unusual"))
            {
                return Err(invalid_catalog());
            }
        }
        let classic_aliases: BTreeSet<_> = catalog.classic_keys.values().collect();
        if classic_aliases.len() != catalog.classic_keys.len()
            || catalog.classic_keys.iter().any(|(local, alias)| {
                !valid_text(alias)
                    || !local
                        .strip_prefix("prts_v1_permanent_")
                        .is_some_and(|item| {
                            extra_ids.contains(format!("prts_v2_permanent_{item}").as_str())
                        })
            })
        {
            return Err(invalid_catalog());
        }
        for group in &catalog.progress {
            if !group.valid() || !ids.insert(&group.good_id) || !ids.insert(&group.progress_id) {
                return Err(invalid_catalog());
            }
        }
        Ok(catalog)
    }

    pub(super) fn add_known_ids<'a>(&'a self, v2: bool, known: &mut BTreeSet<&'a str>) {
        if v2 {
            known.extend(self.permanent.iter().map(|good| good.good_id.as_str()));
            known.extend(self.shop_keys.values().map(|key| key.official_id.as_str()));
            for group in &self.progress {
                known.extend([group.good_id.as_str(), group.progress_id.as_str()]);
            }
        } else {
            known.extend(self.classic_keys.values().map(String::as_str));
        }
    }

    pub(super) fn extra_goods(&self, v2: bool, permanent: bool) -> &[Good] {
        if v2 && permanent {
            &self.permanent
        } else {
            &[]
        }
    }

    pub(super) fn matches_key(&self, v2: bool, local: &str, requested: &str) -> bool {
        self.native_id(v2, local) == Some(requested) || local == requested
    }

    pub(super) fn native_id(&self, v2: bool, local: &str) -> Option<&str> {
        if v2 {
            Some(self.shop_keys.get(local)?.official_id.as_str())
        } else {
            self.classic_keys.get(local).map(String::as_str)
        }
    }

    pub(super) fn shared_key(&self, v2: bool, good: &Good) -> Option<(String, &str)> {
        if v2 && good.good_id.starts_with("prts_v2_permanent_") {
            let classic = format!("prts_v1_permanent_{}", good.item.id);
            let alias = self.classic_keys.get(&classic)?;
            Some((classic, alias))
        } else if !v2 && self.classic_keys.contains_key(&good.good_id) {
            let modern = format!("prts_v2_permanent_{}", good.item.id);
            let alias = self.native_id(true, &modern)?;
            Some((modern, alias))
        } else {
            None
        }
    }

    pub(super) fn supply_time(&self, good: &Good) -> i64 {
        if good.item_supply_time > 0 {
            return good.item_supply_time;
        }
        self.shop_keys
            .get(&good.good_id)
            .map(|key| key.supply_time)
            .unwrap_or(good.item_supply_time)
    }

    pub(super) fn rarity<'a>(&'a self, good: &'a Good) -> &'a str {
        if let Some(rarity) = self
            .shop_keys
            .get(&good.good_id)
            .and_then(|key| key.rarity.as_deref())
        {
            return rarity;
        }
        // 历史特设兑换先列高阶素材，再列中档、低档；货币和经验卷的库存档与稀有度分离。
        match (
            good.rarity.as_deref(),
            good.avail_count,
            good.item.ty.as_str(),
        ) {
            (_, -1, _) => "common",
            (_, _, "GOLD" | "CARD_EXP") => "rare",
            (Some("TIER_4" | "TIER_5" | "TIER_6"), _, _) => "unusual",
            (Some("TIER_3"), _, _) => "rare",
            _ => "common",
        }
    }

    pub(super) fn append_progress(
        &self,
        result: &mut Value,
        package: &Package,
        season_id: &str,
        tables: &CrisisTables,
        now: i64,
    ) {
        if !self.progress_open(tables, now) {
            return;
        }
        for group in &self.progress {
            if group.supported(package) {
                result["permanent"].as_array_mut().expect("permanent list").push(json!({
                    "goodId": group.good_id,
                    "displayName": group.tiers[0].display_name,
                    "item": null,
                    "progressGoodId": group.progress_id,
                    "price": 0,
                    "availCount": 0,
                    "itemSupplyTime": -1,
                    "seasonId": if season_id.is_empty() { "crisis_v2_season_1_1" } else { season_id },
                    "slotId1": 20,
                    "slotId2": group.slot_id,
                    "title": "None",
                    "goodType": "PROGRESS",
                    "isSingle": 1,
                }));
                result["progressGoodList"][&group.progress_id] = Value::Array(
                    group
                        .tiers
                        .iter()
                        .enumerate()
                        .map(|(index, tier)| {
                            json!({
                                "displayName": tier.display_name,
                                "item": tier.item.to_json(),
                                "price": tier.price,
                                "order": index + 1,
                            })
                        })
                        .collect(),
                );
            }
        }
    }

    fn progress_open(&self, tables: &CrisisTables, now: i64) -> bool {
        self.available_from > 0 && tables.v2_schedule.reference_now(now) >= self.available_from
    }
}

/// 其它赛季的原生限时商品记录与当前目录及常设商品没有共同库存。
pub(super) fn history_affects(id: &str, season: &str, permanent: bool) -> bool {
    let Some((id_season, row)) = id
        .strip_prefix("cs_")
        .and_then(|rest| rest.split_once("_shop_"))
    else {
        return true;
    };
    if id_season.len() != 2 || id_season.parse::<u32>().is_err() || row.parse::<u32>().is_err() {
        return true;
    }
    !permanent
        && id_season
            .parse::<u32>()
            .ok()
            .zip(
                season
                    .split('_')
                    .nth(3)
                    .and_then(|value| value.parse::<u32>().ok()),
            )
            .is_some_and(|(recorded, current)| recorded == current)
}

impl Progress {
    fn valid(&self) -> bool {
        [
            &self.good_id,
            &self.progress_id,
            &self.certificate_id,
            &self.activity_shop_id,
        ]
        .into_iter()
        .all(|id| valid_text(id))
            && client_nonnegative(self.slot_id)
            && self.tiers.len() == LAST_ORDER as usize
            && self.tiers.iter().enumerate().all(|(index, tier)| {
                valid_text(&tier.display_name)
                    && valid_text(&tier.item.id)
                    && tier.price > 0
                    && client_nonnegative(tier.price)
                    && tier.item.count == 1
                    && if index == 0 {
                        tier.item.ty == "CHAR"
                    } else {
                        tier.item.ty == "MATERIAL"
                            && tier.item.id.strip_prefix("p_")
                                == Some(self.tiers[0].item.id.as_str())
                    }
            })
    }

    fn supported(&self, package: &Package) -> bool {
        self.tiers[0].item.supported(package) && self.tiers[1].item.supported(package)
    }

    fn paths(&self) -> [([&str; 3], &str); 4] {
        [
            (["shop", "HS", "progressInfo"], &self.certificate_id),
            (["shop", "CLASSIC", "progressInfo"], &self.certificate_id),
            (
                ["tshop", &self.activity_shop_id, "progressInfo"],
                &self.progress_id,
            ),
            (["crisis", "shop", "progressInfo"], &self.progress_id),
        ]
    }

    fn current_order(&self, state: &mut PlayerState, shop: &Value) -> i64 {
        let mut order = recorded_order(&shop["progressInfo"][&self.progress_id]);
        for (path, id) in self.paths() {
            order = order.max(
                state
                    .get(&[path[0], path[1], path[2], id])
                    .as_ref()
                    .map(recorded_order)
                    .unwrap_or(1),
            );
        }
        let char_id = &self.tiers[0].item.id;
        let inst = state
            .get_i64(&["dexNav", "character", char_id, "charInstId"])
            .and_then(|id| char_object(state, id))
            .filter(|data| data.get("charId").and_then(Value::as_str) == Some(char_id));
        let inst = inst.or_else(|| {
            state
                .object_keys(&["troop", "chars"])
                .into_iter()
                .flatten()
                .find_map(|key| {
                    let inst = key.parse().ok().and_then(|id| char_object(state, id))?;
                    (inst.get("charId").and_then(Value::as_str) == Some(char_id)).then_some(inst)
                })
        });
        if let Some(inst) = inst {
            let potential = inst
                .get("potentialRank")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let tokens = state.inventory_count(&self.tiers[1].item.id);
            order = order.max(2 + potential.saturating_add(tokens).clamp(0, LAST_ORDER - 1));
        }
        order
    }
}

fn recorded_order(progress: &Value) -> i64 {
    if progress["count"].as_i64().unwrap_or(0) > 0 {
        return LAST_ORDER + 1;
    }
    progress["order"]
        .as_i64()
        .unwrap_or(1)
        .clamp(1, LAST_ORDER + 1)
}

fn order_projection(order: i64) -> Value {
    json!({"order": order.min(LAST_ORDER), "count": i64::from(order > LAST_ORDER)})
}

pub fn refresh_v2_progress(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
) -> Result<(), RuleError> {
    let catalog = &tables.shop.v2_permanent;
    if !catalog.progress_open(tables, now) {
        return Ok(());
    }
    let mut shop = read_shop(state, true)?;
    if shop
        .get("progressInfo")
        .is_some_and(|progress| !progress.is_object())
    {
        return Err(RuleError::internal("危机合约V2阶梯购买记录无效"));
    }
    if tables.v2_schedule.reference_now(now) >= catalog.coin_transfer_ts
        && ext_get(state, &["crisis", "v2ShopCoinTransferred"]).is_none()
    {
        let previous = read_shop(state, false)?;
        let old_balance = balance(previous.get("coin"))?;
        if old_balance > 0 {
            let new_balance = balance(shop.get("coin"))?
                .checked_add(old_balance)
                .filter(|value| *value <= CLIENT_MAX)
                .ok_or_else(|| RuleError::internal("危机合约赏金转换后余额溢出"))?;
            shop["coin"] = json!(new_balance);
            state.set_value(&["crisis", "shop", "coin"], json!(0))?;
        }
        ext_set(state, &["crisis", "v2ShopCoinTransferred"], json!(true))?;
    }
    for group in &catalog.progress {
        let order = group.current_order(state, &shop);
        shop["progressInfo"][&group.progress_id] = order_projection(order);
    }
    state.set_value(&["crisisV2", "shop"], shop)?;
    Ok(())
}

pub fn buy_v2(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    good_id: &str,
    count: i64,
    perm: Option<i64>,
) -> Result<Vec<Value>, RuleError> {
    let mut next = state.fork();
    refresh_v2_progress(&mut next, tables, now)?;
    let catalog = &tables.shop.v2_permanent;
    let items = if let Some(group) = catalog
        .progress
        .iter()
        .find(|group| group.progress_id == good_id || group.good_id == good_id)
    {
        if count != 1 || perm.is_some_and(|flag| flag != 0 && flag != 1) {
            return Err(RuleError::bad_request("危机合约V2阶梯商品每次只能兑换一档"));
        }
        let package = package
            .filter(|package| catalog.progress_open(tables, now) && group.supported(package))
            .ok_or_else(|| RuleError::bad_request("危机合约V2阶梯商品未开放或缺少内容包"))?;
        buy_progress(&mut next, package, now, group)?
    } else {
        buy(&mut next, package, tables, now, true, good_id, count, perm)?
            .items
            .iter()
            .map(|item| json!({"id": item.id, "count": item.count, "type": item.ty}))
            .collect()
    };
    *state = next;
    Ok(items)
}

fn buy_progress(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group: &Progress,
) -> Result<Vec<Value>, RuleError> {
    let mut shop = read_shop(state, true)?;
    let order = group.current_order(state, &shop);
    let tier = group
        .tiers
        .get((order - 1) as usize)
        .ok_or_else(|| RuleError::bad_request("危机合约V2阶梯商品已兑换完毕"))?;
    let coins = balance(shop.get("coin"))?
        .checked_sub(tier.price)
        .filter(|coins| *coins >= 0)
        .ok_or_else(|| RuleError::bad_request("危机合约商店币不足"))?;
    let reward = RewardBundle::new(&tier.item.id, tier.item.count, &tier.item.ty);
    if reward.item_type != "CHAR" {
        check_capacity(state, &reward, false)?;
    }
    let granted = grant_rewards_with_chars(state, package, now, &[reward])?;
    if granted.reward_items.len() != 1 {
        return Err(RuleError::internal("危机合约V2阶梯商品未完整发放"));
    }
    shop["coin"] = json!(coins);
    let projection = order_projection(order + 1);
    shop["progressInfo"][&group.progress_id] = projection.clone();
    state.set_value(&["crisisV2", "shop"], shop)?;
    for (path, id) in group.paths() {
        if state.get(&path[..2]).is_some_and(|value| value.is_object()) {
            state.set_value(&[path[0], path[1], path[2], id], projection.clone())?;
        }
    }
    Ok(granted.reward_items)
}
