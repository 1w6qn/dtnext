mod worker {
    use crate::persist::{
        OP_SHOP_DECOMPOSE_CLASSIC_POTENTIAL, OP_SHOP_DECOMPOSE_POTENTIAL, OP_SHOP_REFRESH_GP,
        OP_SHOP_REFRESH_MONTHLY, OP_SHOP_USE_VOUCHER_SKIN,
    };
    use crate::*;

    impl ShardWorker {
        /// 可轮转商店在同一候选态上刷新货架并生成列表。
        pub(super) fn shop_list(
            &mut self,
            uid: &str,
            now: i64,
            kind: dtnext_rules::ShopListKind,
        ) -> ShardResult {
            let package = self.resources.package.clone();
            let tables = self.resources.shop.clone();
            let gacha = self.resources.gacha.clone();
            let payment_unavailable = !self.shop_free_cash;
            let render = |player: &mut PlayerWorker| {
                let mut body = tables
                    .list_body(
                        kind,
                        package.as_deref(),
                        &mut player.player,
                        now,
                        gacha.as_deref(),
                    )
                    .map_err(ShardError::unavailable)?;
                if payment_unavailable {
                    dtnext_rules::shop::project_shop_without_payment(
                        kind,
                        &mut body,
                        package.as_deref(),
                        &mut player.player,
                    );
                }
                ShardReply::json_with_delta(&body, &mut player.player, &[], "商店响应体不是对象")
            };
            use dtnext_rules::ShopListKind as Kind;
            if !matches!(
                kind,
                Kind::Low
                    | Kind::High
                    | Kind::Classic
                    | Kind::Extra
                    | Kind::Gp
                    | Kind::Social
                    | Kind::Lmtgs
                    | Kind::Epgs
            ) {
                return render(self.player_mut(uid).map_err(anyhow_to_shard)?);
            }

            let operation = if kind == Kind::Gp {
                OP_SHOP_REFRESH_GP
            } else {
                OP_SHOP_REFRESH_MONTHLY
            };
            self.commit_user_request_checked(uid, now, operation, |player, _| {
                let state = &mut player.player;
                if matches!(kind, Kind::Low | Kind::High | Kind::Classic | Kind::Extra) {
                    dtnext_rules::refresh_monthly_shop(state, &tables, now)?;
                }
                match kind {
                    Kind::Low => {
                        dtnext_rules::refresh_ls_shop(state, &tables, now)?;
                    }
                    Kind::Gp => {
                        dtnext_rules::refresh_gp_shop(state, &tables, now)?;
                    }
                    Kind::Social => {
                        if let Some(package) = package.as_deref() {
                            dtnext_rules::credit_shop::settle_daily_carryover(state, package, now)?;
                        }
                        dtnext_rules::credit_shop::refresh_daily(state, now)?;
                    }
                    Kind::Lmtgs | Kind::Epgs => {
                        if let Some(package) = package.as_deref() {
                            dtnext_rules::limited_shop::settle_expired_contracts(
                                state, package, now,
                            )?;
                        }
                    }
                    Kind::High | Kind::Classic => {
                        dtnext_rules::crisis::shop::refresh_contracts(state, package.as_deref())?;
                    }
                    _ => {}
                }
                render(player)
            })
        }

        pub(super) fn shop_purchase_state(
            &mut self,
            uid: &str,
            good_id_map: serde_json::Value,
            now: i64,
        ) -> ShardResult {
            let tables = self.resources.shop.clone();
            let package = self.resources.package.clone();
            let gacha = self.resources.gacha.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let body = tables.purchase_state(
                &mut player.player,
                &good_id_map,
                package.as_deref(),
                gacha.as_deref(),
                now,
            );
            let count = body
                .get("result")
                .and_then(serde_json::Value::as_object)
                .map(|map| map.len())
                .unwrap_or(0);
            tracing::info!(count, "shop getGoodPurchaseState");
            ShardReply::json_with_delta(&body, &mut player.player, &[], "商店响应体不是对象")
        }

        fn purchase_restrictions(
            &self,
            uid: &str,
        ) -> impl Iterator<Item = &dtnext_config::PurchaseRestrictions> {
            self.purchase_restrictions
                .get("*")
                .into_iter()
                .chain(self.purchase_restrictions.get(uid).filter(|_| uid != "*"))
        }

        pub(crate) fn require_purchase_allowed(
            &self,
            uid: &str,
            id: &str,
            gacha: bool,
        ) -> Result<(), ShardError> {
            let blocked = self.purchase_restrictions(uid).any(|rules| {
                if gacha {
                    rules.gacha.contains(id)
                } else if id.starts_with("CS_") {
                    let canonical = dtnext_rules::shop_buy::strip_revision_suffix(id);
                    rules.shop.iter().any(|banned| {
                        dtnext_rules::shop_buy::strip_revision_suffix(banned) == canonical
                    })
                } else {
                    rules.shop.contains(id)
                }
            });
            if blocked {
                return Err(RuleError::bad_request(if gacha {
                    "该寻访池已停用"
                } else {
                    "该商品已暂停销售"
                })
                .into());
            }
            Ok(())
        }

        pub(super) fn shop_check_forbidden(&mut self, uid: &str) -> ShardResult {
            use std::collections::BTreeSet;
            let mut gacha = BTreeSet::new();
            let mut shop = BTreeSet::new();
            for restrictions in self.purchase_restrictions(uid) {
                gacha.extend(restrictions.gacha.iter());
                shop.extend(restrictions.shop.iter());
            }
            ShardReply::json(&serde_json::json!({"gacha":gacha,"shop":shop}))
        }

        pub(super) fn shop_decompose_potential(
            &mut self,
            uid: &str,
            now: i64,
            classic: bool,
            char_inst_ids: &[String],
        ) -> ShardResult {
            let operation = if classic {
                OP_SHOP_DECOMPOSE_CLASSIC_POTENTIAL
            } else {
                OP_SHOP_DECOMPOSE_POTENTIAL
            };
            self.commit_user_request_checked(uid, now, operation, |player, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法分解潜能道具"))?;
                let outcome = dtnext_rules::decompose_potential_item(
                    &mut player.player,
                    package,
                    now,
                    classic,
                    char_inst_ids,
                )?
                .require_accepted()?;
                let items = serde_json::to_vec(&outcome.items)?;
                let part = player.take_delta_part();
                let body = if classic {
                    response::shop_decompose_classic_potential_item_body(&items, part.as_bytes())
                } else {
                    response::shop_decompose_potential_item_body(&items, part.as_bytes())
                };
                Ok(ShardReply::plain(body))
            })
        }

        pub(super) fn shop_use_voucher_skin(
            &mut self,
            uid: &str,
            now: i64,
            good_id: &str,
            skin_id: Option<&str>,
            item_id: Option<&str>,
            inst_id: Option<i64>,
        ) -> ShardResult {
            self.require_purchase_allowed(uid, good_id, false)?;
            let tables = self.resources.shop.clone();
            self.commit_user_request_checked(
                uid,
                now,
                OP_SHOP_USE_VOUCHER_SKIN,
                |player, package| {
                    dtnext_rules::use_voucher_skin(
                        &mut player.player,
                        package,
                        now,
                        &tables,
                        good_id,
                        skin_id,
                        item_id,
                        inst_id,
                    )?
                    .require_accepted()?;
                    Ok(player.delta_reply(response::shop_use_voucher_skin_body))
                },
            )
        }

        pub(super) fn template_shop_get_good_list(
            &mut self,
            uid: &str,
            now: i64,
            shop_id: &str,
        ) -> ShardResult {
            let mut outcome = match self.resources.template_shop.get_good_list(
                self.resources.package.as_deref(),
                shop_id,
                now,
            ) {
                Ok(outcome) => {
                    if shop_id == "shop_act38side" {
                        self.refresh_act38side(uid, now)?;
                    }
                    outcome
                }
                Err(err) => self
                    .resources
                    .template_shop
                    .unavailable_activity_list(self.resources.package.as_deref(), shop_id, now)
                    .ok_or_else(|| ShardError::from(err))?,
            };
            let tables = &self.resources.template_shop;
            tables.project_act9d0_shop_window(
                self.resources.package.as_deref(),
                shop_id,
                now,
                &mut outcome,
            );
            let data = serde_json::to_vec(&outcome.data)?;
            let edition = tables
                .local_act9d0_shop(self.resources.package.as_deref(), shop_id, now)
                .map(str::to_owned);
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            if let Some(edition) = edition.as_deref() {
                let shop_coin = player.player.get_i64(&["tshop", shop_id, "coin"]);
                let activity_coin =
                    player
                        .player
                        .get_i64(&["activity", "TYPE_ACT9D0", edition, "coin"]);
                tracing::info!(
                    wallet_positive = shop_coin.is_some_and(|coin| coin > 0),
                    activity_positive = activity_coin.is_some_and(|coin| coin > 0),
                    mirrors_agree = shop_coin == activity_coin,
                    "local act9d0 shop preflight"
                );
            }
            Ok(player.delta_reply(|delta| {
                response::template_shop_get_good_list_body(&data, outcome.next_sync_time, delta)
            }))
        }
    }
}

player_operation! { |uid, now|
    ShopList { kind: dtnext_rules::ShopListKind } [Ordinary] => shop_list(kind);
}

player_operation! {
    ShopPurchaseState { good_id_map: serde_json::Value }
    [Skip] |worker, uid, now| worker.shop_purchase_state(uid, good_id_map,now)
}

player_operation! {
    ShopCashPurchaseResult {}
    [Skip] |worker, uid, _now| worker.shop_cash_purchase_result(uid)
}

player_operation! {
    ShopCheckForbidden {}
    [Skip] |worker, uid, _now| worker.shop_check_forbidden(uid)
}

player_operation! { |uid, now|
    ShopDecomposePotential { classic: bool, char_inst_ids: Vec<String> } [Ordinary] =>
        shop_decompose_potential(classic, &char_inst_ids);
    ShopUseVoucherSkin {
        good_id: String,
        skin_id: Option<String>,
        item_id: Option<String>,
        inst_id: Option<i64>,
    } [Ordinary] =>
        shop_use_voucher_skin(&good_id, skin_id.as_deref(), item_id.as_deref(), inst_id);
    TemplateShopGetGoodList { shop_id: String } [Ordinary] => template_shop_get_good_list(&shop_id);
}
