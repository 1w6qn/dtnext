use crate::*;
use serde_json::Value;
use crate::persist::{
    OP_DEPOT_USE_CHAR_VOUCHER, OP_DEPOT_USE_FULL_POTENTIAL, OP_DEPOT_USE_MATERIAL_VOUCHER,
    OP_DEPOT_USE_OPTION_VOUCHER, OP_DEPOT_VOUCHER_GACHA, OP_SHOP_USE_VOUCHER_SKIN,
};

fn item_list(field: &str, items: Vec<Value>) -> Value {
    Value::Object(serde_json::Map::from_iter([(field.to_owned(), Value::Array(items))]))
}

impl ShardWorker {
    /// 凭证详情使用原生 plain 响应，不消费玩家 delta。
    pub(super) fn depot_voucher_detail(&mut self, uid: &str, now: i64, item_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        if item_id == dtnext_rules::shop_buy::REVIEW_SKIN_VOUCHER {
            let detail = dtnext_rules::shop_buy::review_skin_voucher_detail(
                self.resources.package.as_deref(), &self.resources.shop, now,
            ).unwrap_or_else(|| serde_json::json!({}));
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
        ShardReply::json(&serde_json::Map::from_iter([("info".to_owned(), info)]))
    }

    pub(super) fn depot_material_info(&mut self, uid: &str, item_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let info = dtnext_rules::depot::material_info_json_with_table(
            self.resources.package.as_deref(),
            self.resources.voucher.as_deref(),
            item_id,
        )
        .unwrap_or(serde_json::Value::Null);
        ShardReply::json(&serde_json::Map::from_iter([("info".to_owned(), info)]))
    }

    fn commit_depot_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(
            &mut dtnext_state::PlayerState,
            Option<&Package>,
        ) -> ShardResult<Value>,
    ) -> ShardResult {
        self.commit_staged_request(
            uid,
            |staged, package| {
                let version = staged.player.version();
                let notices = dtnext_rules::system_push::RequestNotices::capture(&mut staged.player);
                let body = action(&mut staged.player, package)?;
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
                let reply = ShardReply::json_with_delta(&body, staged, &[], "depot 响应体不是对象")?;
                if changed {
                    worker.append_player_result(uid, now, op, staged)?;
                    if worker.store.is_none() {
                        worker.synthesis_seq = worker.synthesis_seq.wrapping_add(1);
                    }
                }
                Ok(reply)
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
            Ok(item_list("items", outcome.reward_items))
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
            Ok(item_list("charGet", char_get))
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
            Ok(item_list("itemGet", outcome.reward_items))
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
            Ok(Value::Object(serde_json::Map::new()))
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
            let inst_id = inst_id.map(str::parse::<i64>).transpose()
                .map_err(|_| RuleError::bad_request("回顾时装凭证实例 ID 无效"))?;
            let shop = self.resources.shop.clone();
            return self.commit_user_request_checked(uid, now, OP_SHOP_USE_VOUCHER_SKIN, |player, package| {
                let outcome = dtnext_rules::shop_buy::redeem_review_skin(
                    &mut player.player, package, &shop, now, skin, inst_id,
                )?.require_accepted()?;
                let items: Vec<_> = outcome.items.iter().map(|item| item.to_json()).collect();
                let body = item_list("itemGet", items);
                ShardReply::json_with_delta(&body, &mut player.player, &[], "depot 响应体不是对象")
            });
        }
        let voucher = self.resources.voucher.clone();
        self.commit_depot_request(uid, now, OP_DEPOT_USE_OPTION_VOUCHER, |state, package| {
            let outcome = dtnext_rules::depot::use_option_voucher_with_items(
                state, package, voucher.as_deref(), now, item_id, inst_id, voucher_count, choices,
            ).map_err(ShardError::from)?.unwrap_or_default();
            Ok(item_list("itemGet", outcome.reward_items))
        })
    }
}
