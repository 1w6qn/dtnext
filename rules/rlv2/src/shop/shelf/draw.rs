use super::*;

impl Draw<'_, '_> {
    fn available(&self, id: &str) -> bool {
        self.shelf.available(self.previous.as_ref(), id)
    }

    fn candidates(&self, kind: &str) -> Vec<String> {
        let Shelf {
            merchant,
            detail,
            theme,
            ..
        } = *self.shelf;
        if kind == "relic" {
            return self.relic_pool.clone();
        }
        if kind == "ticket" && (merchant.copper_extensions || merchant.grid_merchant) {
            return recruit::profession_tickets(detail, theme);
        }
        item_pool(detail, theme, kind)
            .into_iter()
            .filter(|id| self.available(id))
            .collect()
    }

    fn take(&mut self, kind: &str, price: i64) {
        let mut pool = self.candidates(kind);
        pool.retain(|id| !self.specs.iter().any(|(selected, _)| selected == id));
        if pool.is_empty() {
            return;
        }
        let index = some_or!(
            pool_index(
                &mut self.rng,
                &pool,
                self.shelf.pool_config,
                item_pool_kind(kind)
            ),
            return
        );
        self.specs.push((pool[index].clone(), price));
    }

    // 原包未列出零件进货权重。普通行商加一格，秘境行商将整架（含票位）用于零件。
    pub(super) fn scraps(&mut self, count: usize) -> RuleResult {
        let mut pool = scrap::shop_candidates(self.shelf.pkg);
        pool.sort_unstable();
        for _ in 0..count.min(pool.len()) {
            let index = rng_below(&mut self.rng, pool.len());
            let id = pool.swap_remove(index);
            // PRTS《引擎配件目录》逐件列出购入价。原包 SellPrice 仅用于估价。
            let price = match id.strip_prefix("rogue_6_scrap_") {
                Some("M_01" | "M_02" | "M_15") => 2,
                Some("M_03" | "M_05" | "M_06" | "M_07" | "M_13"
                    | "G_01" | "G_02" | "G_03" | "G_15"
                    | "P_01" | "P_02" | "P_03" | "P_07" | "P_08") => 4,
                Some("M_04" | "G_05" | "G_13" | "G_14" | "G_19") => 6,
                Some("M_08" | "M_09" | "G_04" | "G_17" | "P_04" | "P_05" | "P_06" | "P_09") => 8,
                Some("M_10" | "M_14" | "G_06" | "G_07") => 12,
                Some("M_16") => 16,
                _ => return Err(RuleError::internal(format!("黑流树海零件缺少购入价：{id}"))),
            };
            self.specs.push((id, price));
        }
        Ok(())
    }

    pub(super) fn ticket(&mut self) {
        let Shelf {
            merchant,
            pkg,
            current,
            detail,
            theme,
            node,
            rules,
            pool_config,
            zone,
            high_roll,
            ..
        } = *self.shelf;
        let preferred =
            if (merchant.graded_collection || merchant.copper_extensions || merchant.grid_merchant) && node.is_object() {
                let preferred = band_shop_tickets(
                    pkg,
                    current,
                    detail,
                    theme,
                    "pool_recruit_2",
                    merchant.temporary_ticket,
                    merchant.copper_extensions,
                );
                if preferred.is_empty() && merchant.copper_extensions {
                    // 界园的两个票池名称指向同一货位。
                    band_shop_tickets(pkg, current, detail, theme, "pool_shop_upgrade", None, true)
                } else {
                    preferred
                }
            } else {
                Vec::new()
            };
        let applies = if merchant.copper_extensions || merchant.grid_merchant {
            !preferred.is_empty() && rng_chance(&mut self.rng, rules.preferred_ticket_chance)
        } else {
            preferred.len() == 1
        };
        let preferred_slot = applies
            .then(|| pool_index(&mut self.rng, &preferred, pool_config, PoolKind::ItemTicket))
            .flatten();
        if let Some(index) = preferred_slot {
            self.specs
                .push((preferred[index].clone(), rules.ticket_price));
        } else if zone == 1 && merchant.initial_job_subset && (!merchant.dice_refresh || !high_roll)
        {
            let tickets: Vec<_> = rules
                .first_floor_jobs
                .iter()
                .map(|job| format!("{theme}_recruit_ticket_{job}"))
                .filter(|id| {
                    self.available(id) && detail.dict_record("RecruitTickets", id).is_some()
                })
                .collect();
            if let Some(index) =
                pool_index(&mut self.rng, &tickets, pool_config, PoolKind::ItemTicket)
            {
                self.specs
                    .push((tickets[index].clone(), rules.ticket_price));
            }
        } else {
            self.take("ticket", rules.ticket_price);
        }
    }

    pub(super) fn slots(&mut self) {
        let Shelf {
            merchant,
            detail,
            high_roll,
            rules,
            pool_config,
            zone,
            investigation,
            half,
            pkg,
            ..
        } = *self.shelf;
        let tiered = merchant.graded_collection;
        // 高点优先补两个稀有以上货位。若配置禁用了全部贵重候选，退回普通池。
        let premium = if high_roll {
            let ids: Vec<_> = self
                .relic_pool
                .iter()
                .filter(|id| {
                    detail
                        .dict_record("Items", id)
                        .and_then(|row| row.i64("Rarity"))
                        .is_some_and(|r| r >= rules.premium_min_rarity)
                })
                .cloned()
                .collect();
            pool_pick_indices(
                &mut self.rng,
                &ids,
                rules.premium_slots,
                pool_config,
                PoolKind::ItemRelic,
            )
            .into_iter()
            .map(|i| ids[i].clone())
            .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let slots = if tiered {
            &rules.rogue_4_slots
        } else {
            &rules.normal_slots
        };
        let mut premium = premium.into_iter();
        for (kind, price) in slots {
            if let Some(id) = (kind == "relic").then(|| premium.next()).flatten() {
                self.specs.push((id, rules.premium_price));
            } else {
                self.take(kind, *price);
            }
        }
        if merchant.individual_regions {
            self.take("relic", rules.rogue_3_extra_relic_price);
        }
        // 深埋迷境有独立区域键，即使由初霜湖泽进入也出售维护装置。
        if merchant.individual_regions && (zone != 1 || investigation) {
            self.take("vision", rules.rogue_3_vision_price);
        }
        if merchant.individual_regions && half && !investigation {
            self.take("totem", rules.rogue_3_totem_price);
        }
        if let Some((id, price)) = merchant
            .fragment_stock
            .and_then(|pick| pick(pkg, &mut self.rng))
        {
            self.specs.push((id.to_owned(), price));
        }
    }

    pub(super) fn fill(&mut self, state: &mut PlayerState, bank_slots: usize) -> RuleResult<bool> {
        let Shelf {
            merchant,
            id,
            refresh_generation,
            investigation,
            theme,
            pkg,
            current,
            half,
            rules,
            pool_config,
            ..
        } = *self.shelf;
        let tiered = merchant.graded_collection;
        let bonus_slots = if (merchant.individual_regions || tiered || merchant.copper_extensions || merchant.grid_merchant)
            && !investigation
        {
            let learned = crate::rlv2::development::run_nodes(state, theme);
            native_growth::linked(
                pkg,
                theme,
                learned.as_ref(),
                &current["game"],
                Growth::ShopSlots,
                None,
            )
            .max(0) as usize
        } else {
            0
        };
        let rare_refresh =
            tiered && refresh_generation > 0 && research_shop_permit(current, "temp_update_4");
        let sale_refresh =
            tiered && refresh_generation > 0 && research_shop_permit(current, "temp_update_5");
        let target_goods = bank_slots
            + bonus_slots
            + if merchant.individual_regions {
                if investigation {
                    rules.rogue_3_investigation_target
                } else if half {
                    rules.rogue_3_reduced_price_target
                } else {
                    rules.rogue_3_target[0]
                        + rng_below(
                            &mut self.rng,
                            rules.rogue_3_target[1] - rules.rogue_3_target[0] + 1,
                        )
                }
            } else if tiered {
                if id == "zone_1_shop" {
                    rules.rogue_4_first_target
                } else {
                    rules.rogue_4_target
                }
            } else {
                self.specs.len()
            };
        while self.specs.len() < target_goods {
            let count = self.specs.len();
            if let Some(fill) = merchant.graded_fill {
                fill(
                    pkg,
                    rules,
                    &mut self.rng,
                    &mut self.specs,
                    &self.locked,
                    rare_refresh,
                    pool_config,
                )?;
            } else {
                self.take("relic", rules.relic_price);
            }
            if self.specs.len() == count {
                break;
            }
        }
        Ok(sale_refresh)
    }
}
