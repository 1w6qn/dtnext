use super::*;

// PRTS《长生者宝盒》标注的禁售范围在非标准模式可能存在例外。
fn castle_shop_relic(id: &str) -> bool {
    match id.strip_prefix("rogue_1_relic_") {
        Some("r11" | "r12" | "r13" | "r16" | "r28"
            | "a04" | "a07" | "a10" | "a13" | "a16" | "a19" | "a22" | "a25" | "a28" | "a48"
            | "q31" | "q32" | "q33" | "q34" | "q36" | "q37") => false,
        Some(suffix) => !suffix.starts_with("sp"),
        None => true,
    }
}

// PRTS《珍玩集册》分别标注诡意行商和易与的禁售品。烟烛、典训磁盘由首店单独陈列。
fn copper_shop_relic(rules: &ShelfRules, id: &str, sky: bool, opening: bool) -> bool {
    if id == rules.rogue_5_candle {
        return false;
    }
    let Some(kind) = crate::rlv2::rogue_5_mechanics::relic_key(id) else { return true };
    match kind {
        ("legacy", n) if (rules.rogue_5_disc_span[0]..=rules.rogue_5_disc_span[1]).contains(&n) => false,
        ("legacy", 9) => opening,
        ("legacy", 67 | 111 | 115 | 132 | 133) | ("speg", 2 | 3) => false,
        ("return", 23..=35) => sky,
        ("legacy", 10 | 11 | 26..=36 | 83 | 91 | 93 | 109 | 112..=114 | 116..=131 | 134 | 135 | 150)
        | ("blockg", 2) | ("raidian", 1) | ("speg", 1 | 4..=6) => !sky,
        _ => true,
    }
}

impl<'p> Shelf<'_, 'p> {
    pub(super) fn stock(
        &self,
        state: &mut PlayerState,
        round: ShopRound,
        rng: SeededRng,
    ) -> Draw<'_, 'p> {
        let Self {
            current,
            merchant,
            detail,
            theme,
            node,
            zone,
            rules,
            ..
        } = *self;
        let locked = if !merchant.grid_merchant {
            crate::rlv2::archive::relics::unavailable(state, detail, current, theme)
        } else {
            Default::default()
        };
        // 低点只局部换货，先排除旧货架（含售罄商品），避免抽到原物或货位互换。
        let previous = match round {
            ShopRound::Dice { result: DiceShelf::Partial(_), previous, .. } => Some(previous),
            _ => None,
        };
        let available = |id: &str| self.available(previous.as_ref(), id);
        let fixed_candle = merchant.copper_extensions && zone == 1 && node.is_object()
            && self.refresh_generation == 0
            && crate::ext::ext_get_i64(state, JIYUAN_OPENING_SHOP).is_none();
        let discs: Vec<_> = if fixed_candle {
            dtnext_data::record::key_values(detail.list("Items"))
                .filter_map(|(id, _)| {
                    let n = id
                        .strip_prefix("rogue_5_relic_legacy_")?
                        .parse::<usize>()
                        .ok()?;
                    (rules.rogue_5_disc_span[0]..=rules.rogue_5_disc_span[1])
                        .contains(&n)
                        .then(|| (n, id))
                })
                .collect::<std::collections::BTreeMap<_, _>>()
                .into_values()
                .map(str::to_owned)
                .collect()
        } else {
            Vec::new()
        };
        let relic_pool = if merchant.grid_merchant {
            relics::random_pool(state, detail, current)
                .into_iter()
                .filter(|id| available(id))
                .collect()
        } else if merchant.graded_collection {
            Vec::new()
        } else {
            let castle = theme == "rogue_1"
                && current["game"]["mode"] == "NORMAL";
            item_pool(detail, theme, "relic")
                .into_iter()
                .filter(|id| {
                    !locked.contains(id.as_str())
                        && (!castle || castle_shop_relic(id))
                        && (!merchant.copper_extensions
                            || copper_shop_relic(rules, id, node.is_null(), fixed_candle))
                        && available(id)
                })
                .collect()
        };
        Draw {
            shelf: self,
            rng,
            specs: Vec::new(),
            locked,
            previous,
            relic_pool,
            fixed_candle,
            discs,
        }
    }

    pub(super) fn available(&self, previous: Option<&Value>, id: &str) -> bool {
        let Self { pkg, theme, .. } = *self;
        !previous.is_some_and(|shop| {
            let base = content::base_relic_id(pkg, theme, id);
            shop["goods"]
                .array_items()
                .filter_map(|good| good.field_str("itemId"))
                .any(|id| content::base_relic_id(pkg, theme, id) == base)
        })
    }
}
