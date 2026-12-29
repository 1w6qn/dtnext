use super::*;
use std::collections::BTreeSet;

mod draw;
mod prices;
mod stock;

const JIYUAN_OPENING_SHOP: &[&str] = &["rlv2", "run", "jiyuanOpeningShop"];

struct Shelf<'a, 'p> {
    pkg: &'a Package,
    detail: &'a Record<'p>,
    current: &'a Value,
    theme: &'a str,
    node: &'a Value,
    zone: i64,
    id: &'a str,
    now: i64,
    event_index: i64,
    refresh_generation: i64,
    rules: &'a ShelfRules,
    merchant: &'a MerchantRules,
    pool_config: Option<&'a RunPoolConfig>,
    investigation: bool,
    half: bool,
    high_roll: bool,
}

struct Draw<'a, 'p> {
    shelf: &'a Shelf<'a, 'p>,
    rng: SeededRng,
    specs: Vec<(String, i64)>,
    locked: BTreeSet<&'p str>,
    previous: Option<Value>,
    relic_pool: Vec<String>,
    fixed_candle: bool,
    discs: Vec<String>,
}

pub(in crate::rlv2) fn build_shop_content(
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
    let profile = policy::require(theme)?;
    let merchant = &profile.shop;
    let rules = local_shelf(pkg)?;
    let gold_id = NativeResource::Gold.require(detail)?;
    let (refresh_generation, high_roll) = match &round {
        ShopRound::Direct(n) => (*n, false),
        ShopRound::Dice { result, generation, .. } => (*generation, *result == DiceShelf::Premium),
    };
    let investigation = merchant.individual_regions && current["game"]["mode"] == "CHALLENGE";
    let scrap_shop = merchant.grid_merchant && node["type"] == ROGUE_6_SCRAP_SHOP;
    let investment = !investigation && !scrap_shop
        && profile
            .bank
            .visible_investment(current["game"]["mode"].as_str());
    let has = |key: &str| investment && reward_keys.iter().any(|reward| reward == key);
    let attached = node
        .field_array("attach")
        .is_some_and(|attach| !attach.is_empty());
    let id = if attached {
        String::from("default_shop")
    } else {
        format!("zone_{zone}_shop")
    };
    let half = merchant.half_stock(rules, current, node, zone, &id);
    let rng = SeededRng::new(crate::rlv2::random::keyed(
        state, current, "shop",
        &format!("{zone}|{event_index}|{refresh_generation}"),
    ));
    let shelf = Shelf {
        pkg,
        detail,
        current,
        theme,
        node,
        zone,
        id: &id,
        now,
        event_index,
        refresh_generation,
        rules,
        merchant,
        pool_config,
        investigation,
        half,
        high_roll,
    };
    let mut draw = shelf.stock(state, round, rng);
    if draw.fixed_candle {
        crate::ext::ext_set_i64(state, JIYUAN_OPENING_SHOP, 1)?;
    }
    if scrap_shop {
        draw.scraps(rules.normal_slots.len() + 1)?;
    } else {
        draw.ticket();
        draw.slots();
        if merchant.grid_merchant {
            draw.scraps(1)?;
        }
    }
    let bank_effects = crate::rlv2::trader::bank_effects(detail, &has);
    let sale_refresh = !scrap_shop && draw.fill(state, bank_effects.stock_slots)?;
    let goods = draw.present(state, sale_refresh, gold_id, &has)?;
    shelf.finish(state, goods, profile.bank, bank_effects, investment)
}

impl Draw<'_, '_> {
    fn present(
        self,
        state: &mut PlayerState,
        sale_refresh: bool,
        gold_id: &str,
        has: &dyn Fn(&str) -> bool,
    ) -> RuleResult<Vec<Value>> {
        let shelf = self.shelf;
        let Shelf {
            merchant,
            pkg,
            detail,
            current,
            node,
            rules,
            pool_config,
            zone,
            event_index,
            refresh_generation,
            half,
            ..
        } = *shelf;
        let Draw {
            mut specs,
            mut rng,
            locked,
            relic_pool,
            fixed_candle,
            discs,
            ..
        } = self;
        if let Some(supplement) = merchant.supplement {
            supplement(
                ExtraStock {
                    state,
                    pkg,
                    detail,
                    current,
                    node,
                    rules,
                    relic_pool: &relic_pool,
                    pool_config,
                    zone,
                    event_index,
                    refresh_generation,
                    fixed_candle,
                    discs,
                },
                &mut specs,
                &locked,
                &mut rng,
            );
        }
        let sale_slot =
            (sale_refresh && !half && !specs.is_empty()).then(|| rng_below(&mut rng, specs.len()));
        let mut goods = shelf.price_goods(&specs, sale_slot, gold_id)?;
        if let Some(present) = merchant.present_stock {
            present(pkg, detail, current, node, rules, has, &mut goods, &mut rng);
        }
        Ok(goods)
    }
}

impl Shelf<'_, '_> {
    fn finish(
        &self,
        state: &mut PlayerState,
        goods: Vec<Value>,
        bank_rules: crate::rlv2::trader::BankRules,
        bank_effects: crate::rlv2::trader::BankEffects,
        investment: bool,
    ) -> RuleResult<Value> {
        let Self {
            merchant,
            pkg,
            detail,
            current,
            theme,
            investigation,
            rules,
            now,
            event_index,
            refresh_generation,
            id,
            ..
        } = *self;
        // 首笔投资发生在解锁任何银行奖励之前，傀影首次开通另行判定。
        let mode = current["game"]["mode"].as_str();
        let open = !bank_rules.deferred_open
            && investment
            && mode != Some("MONTH_TEAM")
            && (!bank_rules.normal_only || mode == Some("NORMAL"));
        let can_put = open
            && state.get_i64_or_zero(&["rlv2", "outer", theme, "bank", "current"])
                < crate::rlv2::trader::bank_capacity(detail)?;
        let can_withdraw = open && bank_effects.can_withdraw;
        let can_battle = !bank_rules.deferred_open && bank_effects.can_battle;
        let refresh_count = (merchant.refresh_limit)(state, pkg, current, theme, investigation)?;
        let withdraw_method = if bank_rules.keyed_exchange {
            "exchange"
        } else {
            "fee_add"
        };
        let refresh_method = if merchant.dice_refresh {
            "dice"
        } else {
            "direct"
        };
        let mut bank = json!({
            "open": open,
            "canPut": can_put,
            "canWithdraw": can_withdraw,
            "withdraw": 0,
            "cost": if bank_rules.keyed_exchange { 0 } else { 1 },
        });
        if let Some(limit) = bank_rules.limit_override {
            bank["withdrawLimit"] = json!(limit(pkg, detail, current)?);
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
        if let Some(finish) = merchant.finish_stock {
            finish(
                StockView {
                    rules,
                    state,
                    pkg,
                    detail,
                    current,
                    now,
                    event_index,
                    refresh_generation,
                    refresh_count,
                    node_type: self.node["type"].i64_or_zero(),
                },
                &mut shop,
            )?;
        }
        Ok(shop)
    }
}
