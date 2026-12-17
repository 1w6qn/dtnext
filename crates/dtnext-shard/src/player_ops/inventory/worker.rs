use crate::*;
use crate::persist::{
    OP_BUY_AP, OP_DEPOT_USE_CHAR_VOUCHER, OP_DEPOT_USE_FULL_POTENTIAL,
    OP_DEPOT_USE_MATERIAL_VOUCHER, OP_DEPOT_USE_OPTION_VOUCHER, OP_DEPOT_VOUCHER_GACHA,
    OP_EXCHANGE_DIAMOND_SHARD, OP_RESLOCK, OP_SHOP_USE_VOUCHER_SKIN, OP_USE_ITEMS,
};

impl ShardWorker {
    pub(super) fn reslock(
        &mut self,
        uid: &str,
        now: i64,
        kind: dtnext_rules::ReslockKind,
        item_id: &str,
        inst_id: Option<&str>,
        count: i64,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_RESLOCK, |player, package| {
            player.reslock_response(kind, item_id, inst_id, count, now, package)
        })
    }

    /// 凭证详情使用原生 plain 响应，不消费玩家 delta。
    pub(super) fn depot_voucher_detail(&mut self, uid: &str, now: i64, item_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        if item_id == dtnext_rules::shop_buy::REVIEW_SKIN_VOUCHER {
            let detail = self.resources.shop.as_ref().and_then(|tables| {
                dtnext_rules::shop_buy::review_skin_voucher_detail(
                    self.resources.package.as_deref(), tables, now,
                )
            }).unwrap_or_else(|| serde_json::json!({}));
            return ShardReply::json(&detail);
        }
        let body = dtnext_rules::voucher_info(
            self.resources.package.as_deref(),
            self.resources.voucher.as_deref(),
            item_id,
        )
        .map(|info| dtnext_rules::detail_json(&info))
        .unwrap_or_else(|| serde_json::json!({}));
        ShardReply::json(&body)
    }

    pub(super) fn depot_char_gacha_info(&mut self, uid: &str, item_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let info = dtnext_rules::char_info_json(
            self.resources.package.as_deref(),
            self.resources.voucher.as_deref(),
            item_id,
        )
        .unwrap_or(serde_json::Value::Null);
        ShardReply::json(&serde_json::json!({ "info": info }))
    }

    pub(super) fn depot_material_info(&mut self, uid: &str, item_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let info = dtnext_rules::depot::material_info_json_with_table(
            self.resources.package.as_deref(),
            self.resources.voucher.as_deref(),
            item_id,
        )
        .unwrap_or(serde_json::Value::Null);
        ShardReply::json(&serde_json::json!({ "info": info }))
    }

    fn commit_depot_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(
            &mut dtnext_state::PlayerState,
            Option<&Package>,
        ) -> Result<(serde_json::Value, serde_json::Value), ShardError>,
    ) -> ShardResult {
        self.commit_staged_request(
            uid,
            |staged, package| {
                let version = staged.player.version();
                let notices = dtnext_rules::system_push::RequestNotices::capture(&mut staged.player);
                let (body, _) = action(&mut staged.player, package)?;
                let messages = if staged.player.version() != version {
                    Some(notices.take(&mut staged.player)?)
                } else {
                    None
                };
                Ok((body, messages))
            },
            |worker, staged, (mut body, messages)| {
                let changed = messages.is_some();
                if let Some(mut messages) = messages {
                    messages.extend(worker.reward_notices(uid, staged, now)?);
                    activities::push::merge(&mut body, messages)?;
                }
                let bytes = Self::depot_merged_body(body, &staged.take_delta_fields(&[]))?;
                if changed {
                    worker.append_player_result(uid, now, op, staged)?;
                    if worker.store.is_none() {
                        worker.synthesis_seq = worker.synthesis_seq.wrapping_add(1);
                    }
                }
                Ok(ShardReply::plain(bytes))
            },
        )
    }

    pub(super) fn depot_voucher_gacha(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        char_id: &str,
    ) -> ShardResult {
        let voucher = self.resources.voucher.clone();
        self.commit_depot_request(uid, now, OP_DEPOT_VOUCHER_GACHA, |state, package| {
            let outcome = dtnext_rules::depot::voucher_gacha_with_items(
                state,
                package,
                voucher.as_deref(),
                now,
                item_id,
                inst_id,
                char_id,
            )
            .map_err(ShardError::from)?
            .unwrap_or_default();
            Ok((
                serde_json::json!({ "items": outcome.reward_items }),
                serde_json::json!({ "itemId": item_id, "instId": inst_id, "charId": char_id }),
            ))
        })
    }

    pub(super) fn depot_use_char_voucher(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
    ) -> ShardResult {
        let voucher = self.resources.voucher.clone();
        let seq = self
            .store
            .as_ref()
            .map(ShardStore::next_seq)
            .unwrap_or(self.synthesis_seq.wrapping_add(1));
        self.commit_depot_request(uid, now, OP_DEPOT_USE_CHAR_VOUCHER, |state, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包缺失"))?;
            let mut rng = dtnext_rules::VoucherRng::new(dtnext_rules::voucher_seed(
                uid, seq, now, item_id, 1,
            ));
            let picked = dtnext_rules::plan_char_voucher(
                Some(package),
                voucher.as_deref(),
                item_id,
                &mut rng,
            )
            .map_err(ShardError::from)?;
            let mut char_get = Vec::<serde_json::Value>::new();
            if let Some(picked) = &picked {
                if let Some(outcome) = dtnext_rules::depot::apply_char_voucher_with_table(
                    state,
                    package,
                    voucher.as_deref(),
                    now,
                    item_id,
                    inst_id,
                    picked,
                )
                .map_err(ShardError::from)?
                {
                    char_get.push(Self::char_get_json(&outcome));
                }
            }
            Ok((
                serde_json::json!({ "charGet": char_get }),
                serde_json::json!({
                    "itemId": item_id, "instId": inst_id, "charId": picked.map(|item| item.id),
                }),
            ))
        })
    }

    pub(super) fn depot_use_material_voucher(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        count: Option<i64>,
    ) -> ShardResult {
        let voucher = self.resources.voucher.clone();
        let seq = self
            .store
            .as_ref()
            .map(ShardStore::next_seq)
            .unwrap_or(self.synthesis_seq.wrapping_add(1));
        self.commit_depot_request(uid, now, OP_DEPOT_USE_MATERIAL_VOUCHER, |state, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包缺失"))?;
            let use_count = count.unwrap_or(1);
            let mut rng = dtnext_rules::VoucherRng::new(dtnext_rules::voucher_seed(
                uid, seq, now, item_id, use_count,
            ));
            let picks = dtnext_rules::depot::prepare_material_voucher_with_table(
                state,
                Some(package),
                voucher.as_deref(),
                now,
                item_id,
                inst_id,
                use_count,
                &mut rng,
            )
            .map_err(ShardError::from)?
            .unwrap_or_default();
            let outcome = dtnext_rules::depot::apply_material_voucher_with_table(
                state,
                package,
                voucher.as_deref(),
                now,
                item_id,
                inst_id,
                &picks,
            )
            .map_err(ShardError::from)?
            .unwrap_or_default();
            Ok((
                serde_json::json!({ "itemGet": outcome.reward_items }),
                serde_json::json!({
                    "itemId": item_id, "instId": inst_id, "count": use_count,
                    "picks": picks.iter().map(|item| serde_json::json!({
                        "id": item.id, "count": item.count, "type": item.ty,
                    })).collect::<Vec<_>>(),
                }),
            ))
        })
    }

    pub(super) fn depot_use_full_potential(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        char_inst_id: Option<i64>,
    ) -> ShardResult {
        self.commit_depot_request(uid, now, OP_DEPOT_USE_FULL_POTENTIAL, |state, package| {
            dtnext_rules::use_full_potential(state, package, now, item_id, char_inst_id)
                .map_err(ShardError::from)?;
            Ok((
                serde_json::json!({}),
                serde_json::json!({
                    "itemId": item_id, "charInstId": char_inst_id,
                }),
            ))
        })
    }

    pub(super) fn depot_use_option_voucher(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        voucher_count: Option<i64>,
        choices: &serde_json::Value,
    ) -> ShardResult {
        if item_id == dtnext_rules::shop_buy::REVIEW_SKIN_VOUCHER {
            let selected = choices.as_array()
                .filter(|items| items.len() == 1 && items[0]["count"].as_i64() == Some(1))
                .and_then(|items| items[0]["id"].as_str());
            let Some(skin) = selected.filter(|_| voucher_count.unwrap_or(1) == 1) else {
                return Err(ShardError::from(RuleError::bad_request("必须选择一件回顾时装")));
            };
            let shop = self.resources.shop.clone().unwrap_or_default();
            return self.commit_user_request_checked(uid, now, OP_SHOP_USE_VOUCHER_SKIN, |player, package| {
                let outcome = dtnext_rules::shop_buy::redeem_review_skin(
                    &mut player.player, package, &shop, now, skin, inst_id.and_then(|id| id.parse::<i64>().ok()),
                )?.require_accepted()?;
                let items: Vec<_> = outcome.items.iter().map(|item| item.to_json()).collect();
                let part = player.take_delta_part();
                let body = Self::depot_merged_body(serde_json::json!({"itemGet":items}), &part)?;
                Ok(ShardReply::plain(body))
            });
        }
        let voucher = self.resources.voucher.clone();
        self.commit_depot_request(uid, now, OP_DEPOT_USE_OPTION_VOUCHER, |state, package| {
            let outcome = dtnext_rules::depot::use_option_voucher_with_items(
                state, package, voucher.as_deref(), now, item_id, inst_id, voucher_count, choices,
            ).map_err(ShardError::from)?.unwrap_or_default();
            Ok((serde_json::json!({ "itemGet": outcome.reward_items }), serde_json::json!({
                "itemId": item_id, "instId": inst_id, "voucherCount": voucher_count, "choices": choices,
            })))
        })
    }

    pub(crate) fn buy_ap(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_BUY_AP, |player, package| {
            player.buy_ap_response(now, package)
        })
    }

    pub(crate) fn exchange_diamond_shard(&mut self, uid: &str, now: i64, count: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_EXCHANGE_DIAMOND_SHARD, |player, package| {
            player.exchange_diamond_shard_response(count, package)
        })
    }

    pub(crate) fn use_items(&mut self, uid: &str, now: i64, items: &serde_json::Value) -> ShardResult {
        self.commit_event_request(uid, now, OP_USE_ITEMS, |player, package| {
            player.use_items_response(items, now, package)
        })
    }
}
