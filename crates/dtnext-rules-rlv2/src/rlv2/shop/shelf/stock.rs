use super::*;

impl<'p> Shelf<'_, 'p> {
    pub(super) fn stock(
        &self,
        state: &mut PlayerState,
        round: ShopRound,
        rng: SeededRng,
    ) -> Draw<'_, 'p> {
        let Self {
            pkg,
            current,
            merchant,
            detail,
            event_index,
            theme,
            node,
            zone,
            rules,
            investigation,
            ..
        } = *self;
        let locked = if !investigation && !matches!(merchant.archive, ShelfArchive::None) {
            let archive = state
                .get(&["rlv2", "outer", theme, "collect", "relic"])
                .unwrap_or_default();
            dtnext_data::record::key_values(detail.list("Items"))
                .filter_map(|(id, item)| merchant.is_locked(&archive, id, item).then_some(id))
                .collect::<BTreeSet<_>>()
        } else {
            Default::default()
        };
        // 低点只局部换货，先排除旧货架（含售罄商品），避免抽到原物或货位互换。
        let previous =
            if merchant.dice_refresh && matches!(round, ShopRound::Dice(DiceShelf::Partial(_))) {
                let event = format!("e_{event_index}");
                current["player"]["pending"]
                    .array_items()
                    .find(|entry| entry["index"].as_str() == Some(event.as_str()))
                    .and_then(shop_content)
            } else {
                None
            };
        let available = |id: &str| self.available(previous.as_ref(), id);
        let live_family = |id: &str| {
            content::resolve_relic_family(pkg, current, id).is_none()
                || (content::base_relic_id(pkg, theme, id) == id
                    && !content::has_relic_family(pkg, current, id))
        };
        let fixed_candle = merchant.copper_extensions && zone == 1 && node.is_object();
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
        let relic_pool = if let Some(archived_stock) = merchant.archive_stock {
            archived_stock(state, pkg, detail, current)
                .into_iter()
                .filter(|id| available(id) && live_family(id))
                .collect()
        } else if merchant.graded_collection {
            Vec::new()
        } else {
            item_pool(detail, theme, "relic")
                .into_iter()
                .filter(|id| {
                    !locked.contains(id.as_str())
                        && !(fixed_candle && (id == &rules.rogue_5_candle || discs.contains(id)))
                        && !has_relic(current, id)
                        && live_family(id)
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
